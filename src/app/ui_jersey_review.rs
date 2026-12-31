//! Drawing for the Sports lens (SwiftUI `ExpandedFaceManagementView` sports views): the lens
//! picker, the jersey review queue in the shared queue shell (`SportsReviewSidebar`,
//! `SportsReviewSidebarRow`, `SportsReviewPhotoGroupCard`, `LastReviewStepBar`), the confirmed
//! players strip (`SportsAssistStrip`, `NewPlayerPlaceholderCard`), number badges and tiles on
//! face cards (`FaceGroupCardView`), the jersey dialogs and the loupe's number boxes.

use super::face_workspace::{FaceKeyboardArea, FaceMenu, FaceMenuAction, FaceMenuEntry};
use super::jersey_workspace::{CropKind, FACE_LENS, JerseyMenuAction, JerseyPrompt, QueueAction};
use super::ui_review_queue::{
    ReviewQueueFrame, ReviewQueueHooks, ReviewQueueSpec, icon_button, key_cap, key_cap_on, small_button, tint,
};
use super::*;
use crate::face_grid::{self as grid, ReviewTarget};
use crate::face_id::GroupId;
use crate::jersey_data::{NumberDetection, SPORTS_LENS, VisionRect, file_name_of_url};
use crate::jersey_review::{ReviewAction, ReviewItem, ReviewPhotoGroup, ReviewReason};
use crate::match_roster::TeamSide;
use gpui::{AnyElement, anchored, deferred};

const YELLOW: u32 = 0xfacc15;
const ORANGE: u32 = 0xf59e0b;
const GREEN: u32 = 0x22c55e;
const RED: u32 = 0xef4444;

pub(crate) const JERSEY_QUEUE_SPEC: ReviewQueueSpec = ReviewQueueSpec {
    id: "jersey-review-queue",
    icon: icons::TAG_LIST,
    title: "Review queue",
    subtitle: "Write Names puts confirmed names on photos",
    legend: &[("↑↓", "move"), ("⏎", "confirm"), ("⌫", "reject"), ("E", "edit #"), ("H/A", "side"), ("X", "expand")],
    show_help: |count| tr!("Show the jersey review queue (%lld to check)", count),
    hide_help: || tr!("Hide the jersey review queue"),
};

/// "1 number is in other photos." / "3 numbers are in other photos."
fn numbers_in_other_photos(n: usize) -> String {
    if n == 1 { tr!("1 number is in other photos.").to_string() } else { tr!("%lld numbers are in other photos.", n) }
}

/// The reason line, with "Hard to read — check the number." for uncertain readings.
fn reason_text(item: &ReviewItem) -> String {
    let claim = item.reason.card_text();
    if item.detection.is_uncertain_reading() && item.reason != ReviewReason::NotOnTeamSheet {
        format!("{} {claim}", tr!("Hard to read — check the number."))
    } else {
        claim.to_string()
    }
}

fn title_text(item: &ReviewItem) -> String {
    let n = item.detection.number;
    if item.reason == ReviewReason::NotOnTeamSheet {
        format!("#{n}")
    } else {
        format!("#{n} → {}", item.detection.resolved_player_name.as_deref().unwrap_or("?"))
    }
}

/// `numberMarkerSize`: a box never smaller than 10 pt.
fn marker(w: f32, h: f32) -> (f32, f32) {
    (w.max(10.0), h.max(10.0))
}

/// The SwiftUI-style "?" for an uncertain reading.
fn uncertain_mark(size: f32) -> gpui::Div {
    div()
        .size(px(size))
        .rounded_full()
        .bg(rgb(ORANGE))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size * 0.75))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(0xffffff))
        .child("?")
}

impl PhotoApp {
    // ── Lens picker ─────────────────────────────────────────────────────────────────────────

    /// "Face | Sports", only when more than one lens is available.
    pub(super) fn render_face_lens_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.sports_lens_available() {
            return None;
        }
        let sports = self.sports_lens_active();
        let segment = |id: &'static str, label: &'static str, lens: &'static str, on: bool| {
            div()
                .id(id)
                .px(px(9.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .text_size(px(11.0))
                .when(on, |d| d.bg(rgb(BG_CARD_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                .when(!on, |d| d.text_color(rgb(TEXT_SECONDARY)).hover(|s| s.bg(rgb(BG_CARD))))
                .on_click(cx.listener(move |app, _, _, cx| app.set_face_lens(lens, cx)))
                .child(label)
        };
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .p(px(2.0))
                        .gap(px(2.0))
                        .rounded(px(6.0))
                        .bg(tint(0xffffff, 0.06))
                        .child(segment("face-lens-face", tr!("Face"), FACE_LENS, !sports))
                        .child(segment("face-lens-sports", tr!("Sports"), SPORTS_LENS, sports)),
                )
                .child(div().w(px(1.0)).h(px(16.0)).bg(rgb(BORDER_SUBTLE)))
                .into_any_element(),
        )
    }

    // ── The queue ───────────────────────────────────────────────────────────────────────────

    pub(super) fn render_jersey_review_queue(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ui = &self.sports.ui;
        if !ui.visible {
            return None;
        }
        let session = self.jersey_review_session()?;
        let has_keyboard = self.face_ws.keyboard_area == FaceKeyboardArea::Queue;
        let count: usize = ui.groups.iter().map(|g| g.items.len()).sum();
        let last_step = session.last_step().and_then(|step| {
            let after = &step.changes.first()?.after;
            let name = after.resolved_player_name.as_deref().map(|n| format!(" {n}")).unwrap_or_default();
            let times = if step.changes.len() > 1 { format!(" ×{}", step.changes.len()) } else { String::new() };
            Some(format!("{}: #{}{name}{times}", step.action.label(), after.number))
        });
        let scanning = self.jersey_scanning_here();
        let needs_match = self.jersey_needs_match();
        let empty_text = if needs_match || count > 0 {
            String::new()
        } else if ui.hidden_by_filter > 0 {
            tr!(
                "Nothing to review in the photos the browser's filters show. %@",
                numbers_in_other_photos(ui.hidden_by_filter)
            )
        } else if scanning {
            tr!("Numbers appear here while the photos are scanned.").to_string()
        } else {
            String::new()
        };
        let frame = ReviewQueueFrame {
            count,
            scope_active: session.photo_scope.is_some(),
            hidden_by_filter: ui.hidden_by_filter,
            last_step,
            has_keyboard,
            empty_text,
            empty_footer: None,
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if scanning && let Some((done, total)) = self.jersey_scan_progress() {
            rows.push(
                div()
                    .id("jersey-queue-scanning")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(4.0))
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .tooltip(make_tooltip(tr!("Still scanning. More numbers are added at the end.")))
                    .child(icons::icon(icons::CLOCK_ACTIVITY, 10.0, TEXT_SECONDARY))
                    .child(tr!("Scanning %@", format!("{done}/{total}")))
                    .into_any_element(),
            );
        }
        if needs_match && count == 0 {
            rows.push(self.render_jersey_needs_match(scanning, cx));
        }
        let unlisted = session.unlisted_number_counts();
        for (gi, group) in ui.groups.iter().enumerate() {
            rows.push(self.render_jersey_photo_group(gi, group, &unlisted, has_keyboard, cx));
        }
        let hooks = ReviewQueueHooks {
            state: |app| &mut app.sports.ui.queue,
            on_undo: |app, _, cx| app.jersey_undo(cx),
            on_activate: |app, _, cx| {
                if app.face_ws.keyboard_area != FaceKeyboardArea::Queue {
                    app.face_ws.keyboard_area = FaceKeyboardArea::Queue;
                    app.reveal_jersey_target();
                    cx.notify();
                }
            },
        };
        Some(self.render_review_queue_shell(&JERSEY_QUEUE_SPEC, frame, &ui.queue, hooks, rows, cx))
    }

    /// "Set up the match to start reviewing".
    fn render_jersey_needs_match(&self, scanning: bool, cx: &mut Context<Self>) -> AnyElement {
        let count = self.jersey_review_session().map(|s| s.jersey_number_count()).unwrap_or(0);
        let found = match count {
            0 => String::new(),
            1 if scanning => format!("{} ", tr!("1 jersey number found so far.")),
            1 => format!("{} ", tr!("1 jersey number found.")),
            n if scanning => format!("{} ", tr!("%lld jersey numbers found so far.", n)),
            n => format!("{} ", tr!("%lld jersey numbers found.", n)),
        };
        let mut text = format!("{found}{}", tr!("Choose the teams, so the numbers can be matched to players."));
        if scanning {
            text.push(' ');
            text.push_str(tr!("You can do it while the scan runs."));
        }
        div()
            .id("jersey-needs-match")
            .p(px(20.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .child(icons::icon(icons::TEAM_USERS, 18.0, TEXT_SECONDARY))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr!("Set up the match to start reviewing")),
            )
            .child(div().text_center().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(text))
            .child(
                small_button("jersey-set-up-match".into(), tr!("Set Up Match…"), true)
                    .on_click(cx.listener(|app, _, _, cx| app.open_match_setup(cx))),
            )
            .into_any_element()
    }

    fn render_jersey_photo_group(
        &self,
        index: usize,
        group: &ReviewPhotoGroup,
        unlisted: &BTreeMap<u32, usize>,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if group.items.len() == 1 {
            let item = &group.items[0];
            let same = unlisted.get(&item.detection.number).copied().unwrap_or(0);
            return self.render_jersey_row(item, &[], same, has_keyboard, cx);
        }
        let siblings: Vec<NumberDetection> = group.items.iter().map(|i| i.detection.clone()).collect();
        let open_file = group.file_name.clone();
        div()
            .id(SharedString::from(format!("jersey-photo-group-{index}")))
            .w_full()
            .p(px(6.0))
            .rounded(px(10.0))
            .bg(tint(0xffffff, 0.03))
            .border_1()
            .border_color(tint(0xffffff, 0.1))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .px(px(4.0))
                    .pt(px(2.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("jersey-photo-open-{index}")))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .tooltip(make_tooltip(&tr!("Open %@ in Full Screen", group.file_name)))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.open_photo_by_filename_in_loupe(&open_file, window, cx);
                            }))
                            .child(icons::icon(icons::PHOTO_FRAME, 10.0, TEXT_SECONDARY))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(group.file_name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(tint(0xffffff, 0.08))
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr!("%lld numbers", group.items.len())),
                    ),
            )
            .children(group.items.iter().map(|item| {
                let others: Vec<NumberDetection> =
                    siblings.iter().filter(|d| d.id != item.detection.id).cloned().collect();
                let same = unlisted.get(&item.detection.number).copied().unwrap_or(0);
                self.render_jersey_row(item, &others, same, has_keyboard, cx)
            }))
            .into_any_element()
    }

    /// One claim (`SportsReviewSidebarRow`).
    fn render_jersey_row(
        &self,
        item: &ReviewItem,
        siblings: &[NumberDetection],
        same_number_count: usize,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = &self.sports.ui;
        let id = item.detection.id.clone();
        let is_active = ui.focus.as_deref() == Some(id.as_str());
        let large = is_active && ui.queue.expanded;
        let editing = ui.number_field.as_ref().is_some_and(|f| f.detection_id == id);
        let reason = reason_text(item);
        let reason_color = if item.reason == ReviewReason::NumberOnly { rgb(ORANGE) } else { rgb(TEXT_SECONDARY) };
        let open_id = id.clone();

        let crop_el: AnyElement = if is_active {
            self.render_active_number_crop(&item.detection, cx)
        } else {
            div()
                .id(SharedString::from(format!("jersey-thumb-{id}")))
                .flex_none()
                .cursor_pointer()
                .tooltip(make_tooltip(tr!("Detected number in context — double-click to open the photo")))
                // A click makes the card active (the row's own click); a double-click opens the
                // photo (SwiftUI PR #191 `reviewCardClick`).
                .on_click(cx.listener(move |app, e: &gpui::ClickEvent, window, cx| {
                    if e.click_count() >= 2 {
                        app.open_number_photo(&open_id, window, cx);
                    }
                }))
                .child(self.number_thumb(&item.detection, 48.0))
                .into_any_element()
        };

        let text_block = if large {
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_none()
                        .px(px(12.0))
                        .py(px(2.0))
                        .rounded(px(10.0))
                        .bg(tint(ACCENT_BLUE, 0.18))
                        .border_1()
                        .border_color(tint(ACCENT_BLUE, 0.55))
                        .text_size(px(34.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(format!("#{}", item.detection.number)),
                )
                .when(item.reason != ReviewReason::NotOnTeamSheet, |d| {
                    d.child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .line_clamp(2)
                            .child(item.detection.resolved_player_name.clone().unwrap_or_else(|| "?".into())),
                    )
                })
                .child(div().text_size(px(13.0)).text_color(reason_color).line_clamp(3).child(reason.clone()))
        } else {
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
                        .font_weight(if is_active { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::MEDIUM })
                        .child(title_text(item)),
                )
                .child(div().text_size(px(10.0)).text_color(reason_color).line_clamp(2).child(reason.clone()))
        };

        let team_row = (is_active && item.reason != ReviewReason::AmbiguousSide)
            .then(|| self.render_jersey_team_row(item, large, has_keyboard, cx))
            .flatten();
        // Someone the team sheet is missing: name them, and every reading of the number follows.
        let naming_row = (is_active && item.reason == ReviewReason::NotOnTeamSheet)
            .then(|| self.render_player_naming(item, large, has_keyboard, cx))
            .flatten();
        let actions = self.render_jersey_actions(item, is_active, large, has_keyboard, same_number_count, editing, cx);

        let card_content = if is_active {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(crop_el)
                .child(text_block)
                .children(team_row)
                .children(naming_row)
                .child(actions)
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(div().flex().items_start().gap(px(8.0)).child(crop_el).child(text_block))
                .child(actions)
        };

        let body: AnyElement = if large {
            let max_w = (ui.queue.current_width() - 380.0).max(240.0);
            let dbl_id = id.clone();
            div()
                .flex()
                .items_start()
                .gap(px(12.0))
                .child(div().w(px(300.0)).flex_none().child(card_content))
                .child(
                    div()
                        .id(SharedString::from(format!("jersey-context-{id}")))
                        .flex_1()
                        .min_w_0()
                        .tooltip(make_tooltip(tr!("Double-click to open the photo")))
                        .on_click(cx.listener(move |app, e: &gpui::ClickEvent, window, cx| {
                            if e.click_count() >= 2 {
                                app.open_number_photo(&dbl_id, window, cx);
                            }
                        }))
                        .child(self.render_number_context_preview(&item.detection, siblings, max_w, 440.0)),
                )
                .into_any_element()
        } else {
            card_content.into_any_element()
        };

        let activate_id = id.clone();
        let lit = has_keyboard || editing;
        div()
            .id(SharedString::from(format!("jersey-row-{id}")))
            .w_full()
            .p(px(8.0))
            .rounded(px(8.0))
            .when(is_active, |d| {
                d.bg(tint(ACCENT_BLUE, if lit { 0.15 } else { 0.05 }))
                    .border(px(1.5))
                    .border_color(tint(ACCENT_BLUE, if lit { 1.0 } else { 0.35 }))
            })
            .when(!is_active, |d| d.bg(tint(0xffffff, 0.04)))
            .tooltip(make_tooltip(tr!("Click to make active, then use the keyboard")))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.face_ws.keyboard_area = FaceKeyboardArea::Queue;
                app.set_jersey_focus(Some(activate_id.clone()));
                cx.notify();
            }))
            .child(body)
            .into_any_element()
    }

    /// A small number crop (`NumberCropThumbnail`), "#N" until it loads.
    pub(super) fn number_thumb(&self, d: &NumberDetection, size: f32) -> gpui::Div {
        let image = self.sports.ui.crop(CropKind::Thumb, &d.id);
        div()
            .relative()
            .flex_none()
            .size(px(size))
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(tint(0xffffff, 0.08))
            .child(match image {
                Some(image) => img(image).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                None => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(format!("#{}", d.number))
                    .into_any_element(),
            })
            .when(d.is_uncertain_reading(), |el| el.child(div().absolute().right(px(2.0)).bottom(px(2.0)).child(uncertain_mark(12.0))))
    }

    /// The active card's wide crop with the number boxed (`ActiveNumberContextImage`), 176 pt.
    fn render_active_number_crop(&self, d: &NumberDetection, cx: &mut Context<Self>) -> AnyElement {
        let ui = &self.sports.ui;
        let width = if ui.queue.expanded { 300.0 } else { (ui.queue.current_width() - 7.0 - 16.0 - 16.0).max(200.0) };
        let height = 176.0;
        let open_id = d.id.clone();
        let content: AnyElement = match (ui.crop(CropKind::Context, &d.id), ui.highlights.get(&d.id)) {
            (Some(image), highlight) => {
                let size = image.size(0);
                let (iw, ih) = ((size.width.0 as f32).max(1.0), (size.height.0 as f32).max(1.0));
                let scale = (width / iw).min(height / ih);
                let (fw, fh) = (iw * scale, ih * scale);
                let (ox, oy) = ((width - fw) / 2.0, (height - fh) / 2.0);
                let mut layer = div()
                    .absolute()
                    .left(px(ox))
                    .top(px(oy))
                    .w(px(fw))
                    .h(px(fh))
                    .child(img(image).absolute().top_0().left_0().w(px(fw)).h(px(fh)));
                if let Some(h) = highlight.filter(|h| h.w > 0.0 && h.h > 0.0) {
                    let (bw, bh) = marker(h.w as f32 * fw, h.h as f32 * fh);
                    let (cxp, cyp) = ((h.x + h.w / 2.0) as f32 * fw, (h.y + h.h / 2.0) as f32 * fh);
                    layer = layer.child(
                        div()
                            .absolute()
                            .left(px(cxp - bw / 2.0))
                            .top(px(cyp - bh / 2.0))
                            .w(px(bw))
                            .h(px(bh))
                            .border(px(3.0))
                            .border_color(tint(0x000000, 0.65))
                            .child(div().size_full().border(px(1.5)).border_color(rgb(YELLOW))),
                    );
                }
                layer.into_any_element()
            }
            _ => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_SECONDARY))
                .child(format!("#{}", d.number))
                .into_any_element(),
        };
        div()
            .id(SharedString::from(format!("jersey-active-crop-{}", d.id)))
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded(px(7.0))
            .overflow_hidden()
            .bg(tint(0x000000, 0.35))
            .border_1()
            .border_color(tint(0xffffff, 0.12))
            .cursor_pointer()
            .tooltip(make_tooltip(tr!("Detected number with surrounding context — double-click to open the photo")))
            .on_click(cx.listener(move |app, e: &gpui::ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    app.open_number_photo(&open_id, window, cx);
                }
            }))
            .child(content)
            .when(d.is_uncertain_reading(), |el| {
                el.child(div().absolute().right(px(5.0)).bottom(px(5.0)).child(uncertain_mark(14.0)))
            })
            .into_any_element()
    }

    /// The whole photo with every number boxed (`NumberContextPreview`).
    fn render_number_context_preview(&self, d: &NumberDetection, others: &[NumberDetection], max_w: f32, max_h: f32) -> AnyElement {
        let name = file_name_of_url(&d.image_url);
        let Some(preview) = self.face_ws.photos.get(&name).cloned() else {
            return div()
                .w(px(max_w))
                .h(px(max_w * 0.66))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .text_color(rgb(TEXT_MUTED))
                .child(tr!("Loading photo…"))
                .into_any_element();
        };
        let aspect = preview.width as f32 / preview.height.max(1) as f32;
        let (mut w, mut h) = (max_w, max_w / aspect);
        if h > max_h {
            h = max_h;
            w = h * aspect;
        }
        let rect = |b: &VisionRect| {
            let (bw, bh) = marker(b.w as f32 * w, b.h as f32 * h);
            let (mx, my) = ((b.x + b.w / 2.0) as f32 * w, (1.0 - (b.y + b.h / 2.0)) as f32 * h);
            (mx - bw / 2.0, my - bh / 2.0, bw, bh)
        };
        let mut layer = div()
            .relative()
            .w(px(w))
            .h(px(h))
            .rounded(px(8.0))
            .overflow_hidden()
            .child(img(preview.image.clone()).absolute().top_0().left_0().w(px(w)).h(px(h)));
        for s in others {
            let (x, y, bw, bh) = rect(&s.bounding_box);
            layer = layer
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(bw))
                        .h(px(bh))
                        .border(px(3.0))
                        .border_color(tint(0x000000, 0.55))
                        .child(div().size_full().border(px(1.5)).border_dashed().border_color(tint(0xffffff, 0.75))),
                )
                .child(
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
                        .child(format!("#{}", s.number)),
                );
        }
        let (x, y, bw, bh) = rect(&d.bounding_box);
        layer = layer.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(bw))
                .h(px(bh))
                .border(px(4.0))
                .border_color(tint(0x000000, 0.7))
                .child(div().size_full().border(px(2.0)).border_color(rgb(YELLOW))),
        );
        layer.into_any_element()
    }

    /// The team the number is read for and the switch to the other team's player (T).
    fn render_jersey_team_row(&self, item: &ReviewItem, large: bool, has_keyboard: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.jersey_review_session()?;
        let (current, other_team) = session.claim_teams(&item.detection)?;
        let other_player = session.other_team_match(&item.detection);
        let font = if large { 13.0 } else { 10.5 };
        let k = item.detection.number;
        let kit = current.primary_color;
        let dot_color = gpui::Rgba { r: kit.r as f32, g: kit.g as f32, b: kit.b as f32, a: 1.0 };
        let current_label = div()
            .flex()
            .items_center()
            .gap(px(if large { 6.0 } else { 4.0 }))
            .child(
                div()
                    .size(px(if large { 12.0 } else { 9.0 }))
                    .rounded_full()
                    .bg(dot_color)
                    .border(px(0.5))
                    .border_color(tint(0xffffff, 0.3)),
            )
            .child(div().truncate().text_size(px(font)).font_weight(gpui::FontWeight::MEDIUM).child(current.name.clone()));
        let id = item.detection.id.clone();
        Some(match other_player {
            Some(other) => div()
                .id(SharedString::from(format!("jersey-switch-{id}")))
                .flex()
                .items_center()
                .gap(px(if large { 6.0 } else { 4.0 }))
                .px(px(6.0))
                .py(px(if large { 4.0 } else { 2.0 }))
                .rounded(px(5.0))
                .border_1()
                .border_color(tint(0xffffff, 0.15))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                .tooltip(make_tooltip(&tr!(
                    "Right number, wrong team? Switch to #%lld %@ (%@) (T)",
                    k,
                    other.player_name,
                    other.team_name
                )))
                .on_click(cx.listener(move |app, _, _, cx| app.jersey_decide(&id, QueueAction::SwitchTeam, cx)))
                .child(current_label)
                .child(div().text_size(px(font)).text_color(rgb(TEXT_SECONDARY)).child("⇄"))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(font))
                        .child(format!("{}: {}", other.team_name, other.player_name)),
                )
                .child(key_cap("T", if large { 13.0 } else { 9.0 }, !has_keyboard))
                .into_any_element(),
            None => {
                let help = match other_team {
                    Some(o) => tr!(
                        "Read as %@'s #%lld. Nobody on %@'s team sheet wears that number, so there is no one to switch to.",
                        current.name,
                        k,
                        o.name
                    ),
                    None => tr!("Read as %@'s #%lld.", current.name, k),
                };
                div()
                    .id(SharedString::from(format!("jersey-team-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(if large { 8.0 } else { 6.0 }))
                    .tooltip(make_tooltip(&help))
                    .child(current_label)
                    .when_some(other_team, |d, o| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(if large { 12.0 } else { 10.0 }))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!("%@ has no #%lld", o.name, k)),
                        )
                    })
                    .into_any_element()
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_jersey_actions(
        &self,
        item: &ReviewItem,
        is_active: bool,
        large: bool,
        has_keyboard: bool,
        same_number_count: usize,
        editing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = item.detection.id.clone();
        let cap = if large { 13.0 } else { 9.0 };
        let button = |key: String, label: Option<String>, icon: Option<&'static [u8]>, hint: &'static str, prominent: bool| {
            let mut b = div()
                .id(SharedString::from(key))
                .flex()
                .items_center()
                .gap(px(if large { 6.0 } else { 4.0 }))
                .px(px(if large { 12.0 } else { 7.0 }))
                .py(px(if large { 5.0 } else { 2.0 }))
                .rounded(px(5.0))
                .cursor_pointer()
                .text_size(px(if large { 13.0 } else { 11.0 }));
            b = if prominent {
                b.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)).hover(|s| s.opacity(0.9))
            } else {
                b.bg(tint(0xffffff, 0.08)).border_1().border_color(tint(0xffffff, 0.12)).hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            };
            b.when_some(icon, |d, i| d.child(icons::icon(i, if large { 13.0 } else { 10.0 }, if prominent { 0xffffff } else { TEXT_PRIMARY })))
                .when_some(label, |d, l| d.child(l))
                .when(is_active, |d| d.child(key_cap_on(hint, cap, !has_keyboard, prominent)))
        };
        let mut row = div().flex().items_center().gap(px(6.0)).flex_wrap();
        let k = item.detection.number;
        match item.reason {
            ReviewReason::AmbiguousSide => {
                for (side, label, hint) in [(TeamSide::Home, tr!("Home"), "H"), (TeamSide::Away, tr!("Away"), "A")] {
                    let id = id.clone();
                    row = row.child(
                        button(format!("jersey-side-{label}-{id}"), Some(label.into()), None, hint, false)
                            .on_click(cx.listener(move |app, _, _, cx| app.jersey_decide(&id, QueueAction::Side(side), cx))),
                    );
                }
            }
            ReviewReason::NotOnTeamSheet => {
                let rid = id.clone();
                row = row.child(
                    button(format!("jersey-reject-{id}"), Some(tr!("Reject").into()), Some(icons::CLOSE_X), "⌫", false)
                        .tooltip(make_tooltip(tr!("Not a player's number. It won't come back. (Backspace or N)")))
                        .on_click(cx.listener(move |app, _, _, cx| app.jersey_decide(&rid, QueueAction::Reject, cx))),
                );
                if is_active && same_number_count > 1 {
                    let aid = id.clone();
                    // The expanded queue's large buttons don't fit the full title beside the others.
                    let title = if large {
                        tr!("All %lld", same_number_count)
                    } else {
                        tr!("All %lld × #%lld", same_number_count, k)
                    };
                    row = row.child(
                        button(format!("jersey-reject-all-{id}"), Some(title), None, "⇧⌫", false)
                            .flex_none()
                            .tooltip(make_tooltip(&tr!(
                                "Reject every #%lld that nobody on the team sheet wears (Shift-Backspace or Shift-N)",
                                k
                            )))
                            .on_click(cx.listener(move |app, _, _, cx| app.jersey_decide(&aid, QueueAction::RejectSameNumber, cx))),
                    );
                }
            }
            _ => {
                let cid = id.clone();
                let rid = id.clone();
                row = row
                    .child(
                        button(format!("jersey-confirm-{id}"), Some(tr!("Confirm").into()), Some(icons::CHECK), "⏎", true)
                            .on_click(cx.listener(move |app, _, _, cx| app.jersey_decide(&cid, QueueAction::Confirm, cx))),
                    )
                    .child(
                        button(format!("jersey-reject-{id}"), None, Some(icons::CLOSE_X), "⌫", false)
                            .tooltip(make_tooltip(tr!("Reject this jersey number match (Backspace or N)")))
                            .on_click(cx.listener(move |app, _, _, cx| app.jersey_decide(&rid, QueueAction::Reject, cx))),
                    );
                if !is_active
                    && let Some(other) = self.jersey_review_session().and_then(|s| s.other_team_match(&item.detection))
                {
                    let sid = id.clone();
                    row = row.child(
                        icon_button(SharedString::from(format!("jersey-switch-mini-{id}")), icons::SPLIT_COMPARE, false)
                            .tooltip(make_tooltip(&tr!("Switch to #%lld %@ (%@)", k, other.player_name, other.team_name)))
                            .on_click(cx.listener(move |app, _, _, cx| app.jersey_decide(&sid, QueueAction::SwitchTeam, cx))),
                    );
                }
            }
        }
        row = row.child(div().flex_1());
        // The number field (`NumberCorrectionButton`).
        let hint = if item.reason == ReviewReason::NotOnTeamSheet { "⏎" } else { "E" };
        let eid = id.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!("jersey-edit-{id}")))
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(if large { 10.0 } else { 6.0 }))
                .py(px(if large { 5.0 } else { 2.0 }))
                .rounded(px(5.0))
                .bg(tint(0xffffff, 0.08))
                .border_1()
                .border_color(tint(0xffffff, 0.12))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                .tooltip(make_tooltip(if is_active { tr!("Correct the number (E, C, or type a digit)") } else { tr!("Correct the number") }))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.open_jersey_number_field(&eid, None);
                    cx.notify();
                }))
                .child(icons::icon(icons::PEN_LINE, if large { 13.0 } else { 10.0 }, TEXT_PRIMARY))
                .when(is_active, |d| d.child(key_cap(hint, cap, false))),
        );
        let mut col = div().flex().flex_col().gap(px(6.0)).child(row);
        if editing && let Some(field) = self.sports.ui.number_field.as_ref() {
            col = col.child(self.render_number_entry(tr!("Correct number"), field, large, cx));
        }
        col.into_any_element()
    }

    /// "Name player…" (P) and, while open, its popover: "Add #N to the team sheet" with the
    /// team, the name field and Add (`PlayerNamingButton`).
    fn render_player_naming(&self, item: &ReviewItem, large: bool, has_keyboard: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let roster = self.sports.match_roster.as_ref().filter(|r| r.is_ready())?;
        let id = item.detection.id.clone();
        let number = item.detection.number;
        let open_id = id.clone();
        let button = div()
            .id(SharedString::from(format!("jersey-name-player-{id}")))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if large { 6.0 } else { 4.0 }))
            .px(px(if large { 12.0 } else { 7.0 }))
            .py(px(if large { 5.0 } else { 2.0 }))
            .rounded(px(5.0))
            .cursor_pointer()
            .text_size(px(if large { 13.0 } else { 11.0 }))
            .bg(tint(0xffffff, 0.08))
            .border_1()
            .border_color(tint(0xffffff, 0.12))
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .tooltip(make_tooltip(&tr!("Add who wears #%lld to the team sheet%@", number, " (P)")))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.open_player_naming(&open_id);
                cx.notify();
            }))
            .child(icons::icon(icons::PERSON_PLUS, if large { 13.0 } else { 10.0 }, TEXT_PRIMARY))
            .child(tr!("Name player…"))
            .child(key_cap("P", if large { 13.0 } else { 9.0 }, !has_keyboard));
        let naming = self.sports.ui.player_naming.as_ref().filter(|n| n.detection_id == id);
        let mut col = div().flex().flex_col().gap(px(6.0)).child(div().flex().child(button));
        if let Some(naming) = naming {
            let teams = super::jersey_workspace::naming_teams(roster);
            let chosen = naming.side;
            let field_text = naming.field.text.clone();
            let valid = !field_text.trim().is_empty();
            let caret = div().w(px(1.0)).h(px(if large { 18.0 } else { 13.0 })).bg(rgb(ACCENT_BLUE));
            let text: AnyElement = if field_text.is_empty() {
                div().flex().items_center().child(caret).child(div().text_color(rgb(TEXT_MUTED)).child(tr!("Player name"))).into_any_element()
            } else {
                div().flex().items_center().child(field_text).child(caret).into_any_element()
            };
            let team_picker = (teams.len() > 1).then(|| {
                div().flex().gap(px(2.0)).p(px(2.0)).rounded(px(6.0)).bg(tint(0xffffff, 0.06)).children(teams.iter().map(|(side, team)| {
                    let side = *side;
                    let selected = side == chosen;
                    div()
                        .id(SharedString::from(format!("jersey-name-player-team-{}", side.raw_value())))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .text_size(px(if large { 13.0 } else { 11.0 }))
                        .when(selected, |d| d.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                        .when(!selected, |d| d.hover(|s| s.bg(rgb(BG_CARD_HOVER))))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.set_player_naming_side(side);
                            cx.notify();
                        }))
                        .child(team.name.clone())
                }))
            });
            let footnote = teams
                .iter()
                .find(|(side, _)| *side == chosen)
                .map(|(_, team)| tr!("Every #%lld read for %@ then names this player, still for you to confirm.", number, team.name));
            col = col.child(
                div()
                    .id("jersey-name-player-popover")
                    .p(px(if large { 18.0 } else { 12.0 }))
                    .rounded(px(8.0))
                    .bg(rgb(BG_SIDEBAR))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap(px(if large { 12.0 } else { 8.0 }))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(if large { 16.0 } else { 11.0 }))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr!("Add #%lld to the team sheet", number)),
                    )
                    .children(team_picker)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(if large { 10.0 } else { 6.0 }))
                            .child(
                                div()
                                    .w(px(if large { 240.0 } else { 180.0 }))
                                    .h(px(if large { 28.0 } else { 22.0 }))
                                    .px(px(6.0))
                                    .flex()
                                    .items_center()
                                    .overflow_hidden()
                                    .rounded(px(4.0))
                                    .bg(rgb(BG_INPUT))
                                    .border_1()
                                    .border_color(rgb(ACCENT_BLUE))
                                    .text_size(px(if large { 15.0 } else { 12.0 }))
                                    .child(text),
                            )
                            .child(
                                small_button("jersey-name-player-add".into(), tr!("Add"), true)
                                    .when(!valid, |d| d.opacity(0.4))
                                    .on_click(cx.listener(|app, _, _, cx| app.commit_player_naming(cx))),
                            ),
                    )
                    .children(footnote.map(|text| {
                        div()
                            .w(px(if large { 320.0 } else { 240.0 }))
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(text)
                    })),
            );
        }
        Some(col.into_any_element())
    }

    /// The number field's popover content: title, field and Set.
    fn render_number_entry(&self, title: &str, field: &super::jersey_workspace::NumberField, large: bool, cx: &mut Context<Self>) -> AnyElement {
        let valid = field.parsed().is_some();
        let text: AnyElement = if field.select_all && !field.text.is_empty() {
            div().px(px(2.0)).rounded(px(2.0)).bg(tint(ACCENT_BLUE, 0.45)).child(field.text.clone()).into_any_element()
        } else if field.text.is_empty() {
            div().flex().child(div().w(px(1.0)).h(px(if large { 28.0 } else { 14.0 })).bg(rgb(ACCENT_BLUE))).child(div().text_color(rgb(TEXT_MUTED)).child("0–99")).into_any_element()
        } else {
            div().flex().items_center().child(field.text.clone()).child(div().w(px(1.0)).h(px(if large { 28.0 } else { 14.0 })).bg(rgb(ACCENT_BLUE))).into_any_element()
        };
        div()
            .id("jersey-number-entry")
            .p(px(if large { 14.0 } else { 8.0 }))
            .rounded(px(8.0))
            .bg(rgb(BG_SIDEBAR))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap(px(if large { 10.0 } else { 6.0 }))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(div().text_size(px(if large { 16.0 } else { 11.0 })).font_weight(gpui::FontWeight::MEDIUM).child(title.to_string()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(if large { 10.0 } else { 6.0 }))
                    .child(
                        div()
                            .w(px(if large { 96.0 } else { 56.0 }))
                            .h(px(if large { 40.0 } else { 22.0 }))
                            .px(px(6.0))
                            .flex()
                            .items_center()
                            .rounded(px(4.0))
                            .bg(rgb(BG_INPUT))
                            .border_1()
                            .border_color(rgb(ACCENT_BLUE))
                            .text_size(px(if large { 28.0 } else { 13.0 }))
                            .child(text),
                    )
                    .child(
                        small_button("jersey-number-set".into(), tr!("Set"), true)
                            .when(!valid, |d| d.opacity(0.4))
                            .on_click(cx.listener(|app, _, _, cx| app.commit_jersey_number_field(cx))),
                    ),
            )
            .when(large, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(key_cap("⏎", 11.0, false))
                        .child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child("set"))
                        .child(key_cap("esc", 11.0, false))
                        .child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child("cancel")),
                )
            })
            .into_any_element()
    }

    // ── Confirmed players strip ─────────────────────────────────────────────────────────────

    /// "Confirmed players · written on Apply" with the queue's new player (`SportsAssistStrip`).
    pub(super) fn render_sports_assist_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.sports_lens_active() {
            return None;
        }
        let session = self.jersey_review_session()?;
        let cards = session.confirmed_player_cards();
        let new_player = match &self.face_ws.review_target {
            Some(ReviewTarget::NewPlayer { name }) => Some(name.clone()),
            _ => None,
        };
        if cards.is_empty() && new_player.is_none() {
            return None;
        }
        let placeholder = new_player.map(|name| {
            div()
                .id("sports-new-player")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .border(px(2.0))
                .border_dashed()
                .border_color(rgb(YELLOW))
                .tooltip(make_tooltip(&tr!(
                    "Confirming the number adds %@ here. There is no face to give a group.",
                    name
                )))
                .child(
                    div()
                        .size(px(40.0))
                        .rounded(px(6.0))
                        .bg(tint(YELLOW, 0.12))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::icon(icons::PLUS_SMALL, 16.0, YELLOW)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(div().text_size(px(11.0)).font_weight(gpui::FontWeight::MEDIUM).child(name))
                        .child(div().text_size(px(10.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("New player"))),
                )
        });
        let card_els = cards.into_iter().enumerate().map(|(i, card)| {
            let thumb = card
                .representative_face_id
                .as_deref()
                .and_then(crate::face_id::FaceId::parse)
                .and_then(|f| self.face_thumb(f));
            let ids = card.detection_ids.clone();
            let photos = if card.image_count == 1 { tr!("1 photo").to_string() } else { tr!("%lld photos", card.image_count) };
            div()
                .id(SharedString::from(format!("sports-player-{i}")))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .bg(tint(0xffffff, 0.05))
                .tooltip(make_tooltip(tr!("Confirmed from jersey number — right-click to remove")))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                        app.face_ws.menu = Some(FaceMenu {
                            position: e.position,
                            entries: vec![
                                FaceMenuEntry::item(
                                    tr!("Remove player (reject numbers)"),
                                    FaceMenuAction::Jersey(JerseyMenuAction::RemovePlayer(ids.clone())),
                                )
                                .destructive(),
                            ],
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .size(px(40.0))
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .bg(tint(0xffffff, 0.08))
                        .child(match thumb {
                            Some(image) => img(image).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                            None => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icons::icon(icons::PERSON_PLUS, 16.0, TEXT_MUTED))
                                .into_any_element(),
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(div().text_size(px(11.0)).font_weight(gpui::FontWeight::MEDIUM).child(card.name.clone()))
                        .child(div().text_size(px(10.0)).text_color(rgb(TEXT_SECONDARY)).child(photos)),
                )
        });
        Some(
            div()
                .flex_none()
                .px(px(12.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(icons::icon(icons::SHIELD_CHECK, 10.0, GREEN))
                        .child(div().text_size(px(11.0)).font_weight(gpui::FontWeight::MEDIUM).child(tr!("Confirmed players")))
                        .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).child(tr!("· written on Apply"))),
                )
                .child(
                    div()
                        .id("sports-player-strip")
                        .flex()
                        .gap(px(8.0))
                        .overflow_x_scroll()
                        .children(placeholder)
                        .children(card_els),
                )
                .into_any_element(),
        )
    }

    // ── Face cards: number badge and tiles ──────────────────────────────────────────────────

    /// "#N" before a group's name: one click assigns the one matching player of an unnamed
    /// group; otherwise (or with ⌥) the options menu.
    pub(super) fn render_number_badge(&self, group: GroupId, number: u32, named: bool, cx: &mut Context<Self>) -> AnyElement {
        let matches = self.roster_matches_for(number);
        let actionable = !named && !matches.is_empty();
        let team_mode = self
            .sports
            .match_roster
            .as_ref()
            .is_some_and(|r| r.effective_mode() == crate::match_roster::MatchMode::Team);
        let ready = self.sports.match_roster.as_ref().is_some_and(|r| r.is_ready());
        let tooltip = if !named {
            match matches.as_slice() {
                [m] => tr!(
                    "Click to assign #%lld %@%@ (Option-click for options)",
                    number,
                    m.player_name,
                    if team_mode { format!(" ({})", m.team_name) } else { String::new() }
                ),
                [] if ready => tr!("#%lld is not on the current team sheet — click for options", number),
                [] => tr!("No team sheet configured — click for options").to_string(),
                _ => tr!("Click to choose player for #%lld", number),
            }
        } else if matches.is_empty() {
            tr!("Click to change or clear jersey number #%lld", number)
        } else {
            tr!("Click to assign a player with #%lld or change number", number)
        };
        let quick = (!named && matches.len() == 1).then(|| matches[0].side);
        div()
            .id(SharedString::from(format!("face-card-number-{group}")))
            .flex_none()
            .h(px(20.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::BOLD)
            .when(actionable, |d| d.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
            .when(!actionable, |d| d.bg(tint(0xffffff, 0.12)).text_color(rgb(TEXT_PRIMARY)))
            .tooltip(make_tooltip(&tooltip))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if let Some(side) = quick
                        && !e.modifiers.alt
                    {
                        app.run_jersey_menu_action(JerseyMenuAction::NameFromRoster { group, number, side }, window, cx);
                        return;
                    }
                    app.face_ws.menu = Some(FaceMenu { position: e.position, entries: app.number_badge_menu(group, number) });
                    cx.notify();
                }),
            )
            .child(format!("#{number}"))
            .into_any_element()
    }

    /// The badge's menu (`buildNumberQuickAssignMenu`).
    fn number_badge_menu(&self, group: GroupId, number: u32) -> Vec<FaceMenuEntry> {
        let matches = self.roster_matches_for(number);
        let team_mode = self
            .sports
            .match_roster
            .as_ref()
            .is_some_and(|r| r.effective_mode() == crate::match_roster::MatchMode::Team);
        let ready = self.sports.match_roster.as_ref().is_some_and(|r| r.is_ready());
        let current = self.face_db.cluster(group).and_then(|c| c.name.clone()).map(|n| n.trim().to_lowercase());
        let mut entries = Vec::new();
        if matches.is_empty() {
            let text = if ready {
                tr!("#%lld is not on the current team sheet", number)
            } else {
                tr!("No team sheet configured for this folder").to_string()
            };
            entries.push(FaceMenuEntry::item(text, FaceMenuAction::Jersey(JerseyMenuAction::ResolveNames)).enabled(false));
        }
        for m in &matches {
            let suffix = if team_mode { format!(" ({})", m.team_name) } else { String::new() };
            entries.push(
                FaceMenuEntry::item(
                    tr!("Assign #%lld %@%@", number, m.player_name, suffix),
                    FaceMenuAction::Jersey(JerseyMenuAction::NameFromRoster { group, number, side: m.side }),
                )
                .checked(current.as_deref() == Some(m.player_name.trim().to_lowercase().as_str())),
            );
        }
        entries.push(FaceMenuEntry::Separator);
        if ready {
            entries.push(FaceMenuEntry::item(tr!("Name from Team Sheet…"), FaceMenuAction::Jersey(JerseyMenuAction::NameFromTeamSheet(group))));
        }
        entries.push(FaceMenuEntry::item(tr!("Change Number…"), FaceMenuAction::Jersey(JerseyMenuAction::AssignNumber(group))));
        if self.face_db.cluster(group).is_some_and(|c| c.extra.contains_key("manualNumber")) {
            entries.push(FaceMenuEntry::item(tr!("Clear Manual Number"), FaceMenuAction::Jersey(JerseyMenuAction::ClearManualNumber(group))));
        }
        entries
    }

    /// The group header menu's sports entries, in SwiftUI's order after Rename / Reset and
    /// before the exclusion toggle.
    pub(super) fn sports_header_entries(&self, group: GroupId) -> Vec<FaceMenuEntry> {
        let mut entries = Vec::new();
        let sports = self.sports_lens_active();
        let ready = self.sports.match_roster.as_ref().is_some_and(|r| r.is_ready());
        if sports && ready {
            entries.push(FaceMenuEntry::item(tr!("Name from Team Sheet…"), FaceMenuAction::Jersey(JerseyMenuAction::NameFromTeamSheet(group))));
        }
        let staff = self.sports.match_roster.as_ref().map(|r| r.tagged_staff()).unwrap_or_default();
        if !staff.is_empty() {
            let current = self.face_db.cluster(group).and_then(|c| c.name.clone());
            entries.push(FaceMenuEntry::item(tr!("Name as Coach / Staff"), FaceMenuAction::Jersey(JerseyMenuAction::ResolveNames)).enabled(false));
            for s in staff {
                let role = s.member.display_role().to_string();
                let detail = if s.team_name.is_empty() { role } else { format!("{role}, {}", s.team_name) };
                let name = s.member.trimmed_name().to_string();
                entries.push(
                    FaceMenuEntry::item(
                        format!("    {name} ({detail})"),
                        FaceMenuAction::Jersey(JerseyMenuAction::NameAsStaff { group, name: name.clone() }),
                    )
                    .checked(current.as_deref() == Some(name.as_str())),
                );
            }
        }
        if sports {
            entries.push(FaceMenuEntry::item(tr!("Assign Number…"), FaceMenuAction::Jersey(JerseyMenuAction::AssignNumber(group))));
        }
        entries
    }

    /// A confirmed number after a group's faces (`FaceThumbnailSubview.configure(number:)`).
    pub(super) fn render_number_tile(&self, d: &NumberDetection, group: GroupId, x: f32, y: f32, cx: &mut Context<Self>) -> AnyElement {
        let id = d.id.clone();
        let selected = self.sports.ui.selected_number.as_deref() == Some(id.as_str());
        let file = file_name_of_url(&d.image_url);
        let image = self.sports.ui.crop(CropKind::Tile, &id);
        let click_id = id.clone();
        let menu_id = id.clone();
        let number = d.number;
        div()
            .id(SharedString::from(format!("number-tile-{id}")))
            .absolute()
            .left(px(x))
            .top(px(y))
            .size(px(grid::FACE_TILE))
            .rounded(px(4.0))
            .overflow_hidden()
            .bg(tint(0xffffff, 0.05))
            .when(selected, |el| el.border(px(3.0)).border_color(rgb(ACCENT_BLUE)))
            .tooltip(make_tooltip(&tr!(
                "%@: tagged by jersey number. Double-click or press Space to open the photo, right-click for more.",
                file
            )))
            .on_click(cx.listener(move |app, e: &gpui::ClickEvent, window, cx| {
                app.sports.ui.selected_number = Some(click_id.clone());
                app.selected_face_detections.clear();
                if e.click_count() >= 2 {
                    app.open_number_photo(&click_id, window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                    app.sports.ui.selected_number = Some(menu_id.clone());
                    app.face_ws.menu = Some(FaceMenu { position: e.position, entries: app.number_tile_menu(&menu_id, group, number) });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(match image {
                Some(image) => img(image).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                None => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(16.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(format!("#{number}"))
                    .into_any_element(),
            })
            .child(
                div()
                    .absolute()
                    .left(px(3.0))
                    .bottom(px(3.0))
                    .px(px(4.0))
                    .rounded_full()
                    .bg(tint(0x000000, 0.65))
                    .text_size(px(9.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(0xffffff))
                    .child(format!("#{number}")),
            )
            .into_any_element()
    }

    /// Preview Photo, Correct Number…, Move to ‹group›, Remove #N from ‹group›.
    fn number_tile_menu(&self, id: &str, group: GroupId, number: u32) -> Vec<FaceMenuEntry> {
        let group_name = self.face_db.cluster(group).and_then(|c| c.name.clone()).unwrap_or_else(|| tr!("this group").into());
        let mut entries = vec![
            FaceMenuEntry::item(tr!("Preview Photo"), FaceMenuAction::Jersey(JerseyMenuAction::PreviewNumber(id.to_string()))),
            FaceMenuEntry::item(tr!("Correct Number…"), FaceMenuAction::Jersey(JerseyMenuAction::CorrectNumber(id.to_string()))),
        ];
        let mut targets: Vec<(GroupId, String)> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| c.id != group && !c.ignored)
            .filter_map(|c| Some((c.id, c.name.clone().filter(|n| !n.trim().is_empty())?)))
            .collect();
        targets.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        if !targets.is_empty() {
            entries.push(FaceMenuEntry::Separator);
            for (g, name) in targets.into_iter().take(30) {
                entries.push(FaceMenuEntry::item(
                    tr!("Move to %@", name),
                    FaceMenuAction::Jersey(JerseyMenuAction::MoveNumber { detection: id.to_string(), group: g }),
                ));
            }
        }
        entries.push(FaceMenuEntry::Separator);
        entries.push(
            FaceMenuEntry::item(
                tr!("Remove #%lld from %@", number, group_name),
                FaceMenuAction::Jersey(JerseyMenuAction::RemoveNumber(id.to_string())),
            )
            .destructive(),
        );
        entries
    }

    // ── Dialogs ─────────────────────────────────────────────────────────────────────────────

    /// "Assign Jersey Number", "Correct Number" and "Name from Team Sheet".
    pub(super) fn render_jersey_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.sports.ui.prompt.as_ref()?;
        let field = prompt.field();
        let (title, message, button, width): (String, String, &str, f32) = match prompt {
            JerseyPrompt::AssignNumber { .. } => (
                tr!("Assign Jersey Number").into(),
                tr!("Enter a number (0–99), or leave blank to clear. This labels the group only — it isn't written to Person Shown.").into(),
                tr!("Set"),
                380.0,
            ),
            JerseyPrompt::CorrectNumber { file_name, .. } => (
                tr!("Correct Number").into(),
                tr!(
                    "Enter the number on the shirt in %@ (0–99). It goes back to the review queue with the matching player.",
                    file_name
                ),
                tr!("Set"),
                380.0,
            ),
            JerseyPrompt::TeamSheet { .. } => (tr!("Name from Team Sheet").into(), String::new(), tr!("Assign Name"), 640.0),
        };
        let text_el: AnyElement = if field.select_all && !field.text.is_empty() {
            div().px(px(2.0)).rounded(px(2.0)).bg(tint(ACCENT_BLUE, 0.45)).child(field.text.clone()).into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .child(field.text.clone())
                .child(div().w(px(1.0)).h(px(14.0)).bg(rgb(ACCENT_BLUE)))
                .when(field.text.is_empty(), |d| {
                    d.child(div().text_color(rgb(TEXT_MUTED)).child(match prompt {
                        JerseyPrompt::TeamSheet { .. } => "Number or name",
                        _ => "0–99",
                    }))
                })
                .into_any_element()
        };
        let field_el = div()
            .w(px(160.0))
            .h(px(24.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .bg(rgb(BG_INPUT))
            .border_1()
            .border_color(rgb(ACCENT_BLUE))
            .text_size(px(13.0))
            .child(text_el);
        let body: AnyElement = match prompt {
            JerseyPrompt::TeamSheet { field, index, .. } => self.render_team_sheet_body(&field.text, *index, field_el, cx),
            _ => div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(message))
                .child(field_el)
                .into_any_element(),
        };
        Some(
            deferred(
                anchored().position(point(px(0.0), px(0.0))).child(
                    div()
                        .id("jersey-prompt-backdrop")
                        .occlude()
                        .w(px(10000.0))
                        .h(px(10000.0))
                        .bg(tint(0x000000, 0.35))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|app, _, _, cx| {
                                app.sports.ui.prompt = None;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id("jersey-prompt")
                                .absolute()
                                .left(px(160.0))
                                .top(px(120.0))
                                .w(px(width))
                                .p(px(16.0))
                                .rounded(px(10.0))
                                .bg(rgb(BG_SIDEBAR))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .flex()
                                .flex_col()
                                .gap(px(12.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(div().text_size(px(13.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                                .child(body)
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap(px(8.0))
                                        .child(small_button("jersey-prompt-cancel".into(), tr!("Cancel"), false).on_click(cx.listener(
                                            |app, _, _, cx| {
                                                app.sports.ui.prompt = None;
                                                cx.notify();
                                            },
                                        )))
                                        .child(
                                            small_button("jersey-prompt-ok".into(), button, true)
                                                .on_click(cx.listener(|app, _, _, cx| app.commit_jersey_prompt(cx))),
                                        ),
                                ),
                        ),
                ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    /// The team sheet's columns with the matches for the typed text.
    fn render_team_sheet_body(&self, text: &str, index: usize, field_el: gpui::Div, cx: &mut Context<Self>) -> AnyElement {
        let Some(sheet) = self.jersey_team_sheet() else {
            return div().child(tr!("No team sheet configured for this folder")).into_any_element();
        };
        let matches: Vec<String> = sheet.matches(text).iter().map(|e| e.id.clone()).collect();
        let searching = !text.trim().is_empty();
        let target = (!matches.is_empty()).then(|| matches[index.min(matches.len() - 1)].clone());
        let target_name = target
            .as_ref()
            .and_then(|t| sheet.columns.iter().flat_map(|c| c.entries.iter()).find(|e| &e.id == t))
            .map(|e| e.name.clone());
        let hint = if !searching {
            tr!("Click a name, or type a number and press Return.").to_string()
        } else {
            match (&target_name, matches.len()) {
                (None, _) => tr!("Nobody on the team sheet matches.").to_string(),
                (Some(_), n) if n > 1 => tr!("%lld matches — ↑↓ to choose, Return to assign.", n),
                (Some(name), _) => tr!("Return assigns %@.", name),
            }
        };
        let group = match &self.sports.ui.prompt {
            Some(JerseyPrompt::TeamSheet { group, .. }) => *group,
            _ => return div().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(field_el)
                    .child(div().truncate().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child(hint)),
            )
            .child(
                div().flex().gap(px(1.0)).h(px(440.0)).children(sheet.columns.iter().enumerate().map(|(ci, column)| {
                    div()
                        .id(SharedString::from(format!("team-sheet-col-{ci}")))
                        .flex_1()
                        .min_w_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(div().px(px(8.0)).py(px(6.0)).text_size(px(13.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(column.team_name.clone()))
                        .when(column.entries.is_empty(), |d| {
                            d.child(div().p(px(8.0)).text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("No players on this team sheet.")))
                        })
                        .children(column.entries.iter().map(|entry| {
                            let is_target = target.as_deref() == Some(entry.id.as_str());
                            let dimmed = searching && !matches.contains(&entry.id);
                            let pick = entry.clone();
                            div()
                                .id(SharedString::from(format!("team-sheet-{}", entry.id)))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .when(is_target, |d| d.bg(tint(ACCENT_BLUE, 0.25)))
                                .when(!is_target, |d| d.hover(|s| s.bg(rgb(BG_CARD_HOVER))))
                                .when(dimmed, |d| d.opacity(0.4))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.sports.ui.prompt = None;
                                    app.name_group_from_sheet_entry(group, &pick, cx);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(28.0))
                                        .text_size(px(12.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(entry.number.map(|n| n.to_string()).unwrap_or_default()),
                                )
                                .child(div().flex_1().truncate().text_size(px(12.0)).child(entry.name.clone()))
                                .when_some(entry.role.clone(), |d, role| {
                                    d.child(div().text_size(px(10.0)).text_color(rgb(TEXT_SECONDARY)).child(role))
                                })
                        }))
                })),
            )
            .into_any_element()
    }

    // ── Scan line and loupe ─────────────────────────────────────────────────────────────────

    /// "Scanning jersey numbers (x/y) — …" with Stop, while the open folder's pass runs.
    pub(super) fn render_jersey_scan_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.jersey_scanning_here() {
            return None;
        }
        let (done, total) = self.jersey_scan_progress()?;
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(14.0))
                .py(px(5.0))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .text_size(px(11.0))
                .text_color(rgb(TEXT_SECONDARY))
                .child(div().flex_1().child(crate::jersey_scan::progress_text(done, total)))
                .child(small_button("jersey-scan-stop".into(), tr!("Stop"), false).on_click(cx.listener(|app, _, _, cx| {
                    app.cancel_jersey_scan();
                    cx.notify();
                })))
                .into_any_element(),
        )
    }

    /// Number boxes on the loupe photo: every number in the Sports lens (while face boxes
    /// show), and the one opened from the queue or a tile in any lens, with its name.
    pub(super) fn loupe_number_overlays(&self, file_name: &str, show_boxes: bool) -> Vec<AnyElement> {
        let Some(session) = self.jersey_review_session() else { return Vec::new() };
        let sports = self.sports_lens_active() && show_boxes;
        let highlight = self.sports.ui.loupe_highlight.as_deref();
        let key = crate::swift_url::normalize(file_name, crate::swift_url::Form::Nfc);
        session
            .data
            .number_detections
            .iter()
            .filter(|d| file_name_of_url(&d.image_url) == key)
            .filter(|d| sports || highlight == Some(d.id.as_str()))
            .map(|d| {
                let lit = highlight == Some(d.id.as_str());
                let (x, y, w, h) = d.bounding_box.to_top_left();
                let label = match (&d.resolved_player_name, lit) {
                    (Some(name), true) => format!("#{} {name}", d.number),
                    _ => format!("#{}", d.number),
                };
                div()
                    .absolute()
                    .left(relative(x as f32))
                    .top(relative(y as f32))
                    .w(relative(w as f32))
                    .h(relative(h as f32))
                    .border(px(if lit { 3.0 } else { 2.0 }))
                    .border_color(if lit { rgb(YELLOW) } else { rgb(RED) })
                    .child(
                        div()
                            .absolute()
                            .top(px(-18.0))
                            .left_0()
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .bg(tint(0x000000, 0.7))
                            .whitespace_nowrap()
                            .text_size(px(10.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if lit { rgb(YELLOW) } else { rgb(0xffffff) })
                            .child(label),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// Sports lens: "#9 Alice" on a face's loupe tag.
    pub(super) fn loupe_face_label(&self, group: GroupId, name: &str) -> String {
        match self.group_number(group) {
            Some(n) => format!("#{n} {name}"),
            None => name.to_string(),
        }
    }

    /// The last decision's crop for the shell's bar (kept for the bar's outcome colours).
    #[allow(dead_code)]
    fn last_step_tint(action: ReviewAction) -> u32 {
        match action {
            ReviewAction::Confirmed => GREEN,
            ReviewAction::Rejected => RED,
            _ => TEXT_SECONDARY,
        }
    }
}
