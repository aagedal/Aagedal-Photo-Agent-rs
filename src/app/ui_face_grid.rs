//! The face workspace's grid side (SwiftUI `ExpandedFaceManagementView` toolbar, scan line,
//! sharpness row and priority strip; `FaceGroupCardView` cards and tiles drawn over the
//! `FaceGroupWaterfallLayout`; the count overlay; menus; hover surroundings). Only cards near
//! the visible rows are drawn: the waterfall gives every card's frame without layout.

use super::face_workspace::{FaceKeyboardArea, FaceMenu, FaceMenuAction, FaceMenuEntry};
use super::jersey_workspace::JerseyMenuAction;
use super::ui_review_queue::{icon_button, small_button, tint};
use super::*;
use crate::face_grid::{self as grid, CardId, GridCard, GroupSortMode};
use crate::face_id::{FaceId, GroupId};
use crate::l10n::tr;
use gpui::{AnyElement, anchored, deferred};

const YELLOW: u32 = 0xfacc15;
const ORANGE: u32 = 0xf59e0b;
/// Cards this far outside the visible rows are drawn too, for smooth scrolling.
const OVERSCAN: f32 = 400.0;

/// Faces (or a whole group) being dragged onto a card.
#[derive(Clone)]
pub(super) struct FaceDrag {
    faces: Vec<FaceId>,
    /// A dragged group header: dropping it on another group merges.
    group: Option<GroupId>,
    image: Option<Arc<RenderImage>>,
}

/// The 64×64 drag image, centred on the pointer.
pub(super) struct FaceDragPreview {
    image: Option<Arc<RenderImage>>,
    count: usize,
    offset: Point<Pixels>,
}

impl Render for FaceDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(self.offset.x - px(32.0))
            .top(self.offset.y - px(32.0))
            .size(px(64.0))
            .rounded(px(6.0))
            .overflow_hidden()
            .border_2()
            .border_color(rgb(ACCENT_BLUE))
            .bg(rgb(BG_CARD))
            .opacity(0.9)
            .child(match self.image.clone() {
                Some(image) => img(image)
                    .size(px(64.0))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => div().into_any_element(),
            })
            .when(self.count > 1, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(2.0))
                        .right(px(2.0))
                        .px(px(5.0))
                        .rounded_full()
                        .bg(rgb(ACCENT_BLUE))
                        .text_size(px(10.0))
                        .text_color(rgb(0xffffff))
                        .child(self.count.to_string()),
                )
            })
    }
}

impl PhotoApp {
    /// The face workspace: toolbar, rows above the grid, the grid and the review queue.
    pub(super) fn render_face_grid_workspace(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(self.render_face_grid(cx))
            .children(self.render_face_review_queue(cx))
            .children(self.render_jersey_review_queue(cx));
        div()
            .id("face-workspace")
            .size_full()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, window, cx| {
                    // Clicks close a review card's hover preview.
                    if app.dismiss_queue_preview() {
                        cx.notify();
                    }
                    app.end_face_name_editing_on_click(window, cx)
                }),
            )
            .child(self.render_face_toolbar(cx))
            .children(self.render_face_scan_line(cx))
            .children(self.render_jersey_scan_line(cx))
            .children(self.render_sports_assist_strip(cx))
            .child(self.render_face_filter_row(cx))
            .child(self.render_face_priority_strip(cx))
            .child(body)
            .children(self.render_face_menu(cx))
            .children(self.render_face_hover_preview())
            .children(self.render_jersey_prompt(cx))
            .into_any_element()
    }

    /// A click outside an open name field: the card's field commits (as SwiftUI's does when it
    /// stops editing); the queue's cancels.
    fn end_face_name_editing_on_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_input {
            Some(InputFieldId::RenameFaceCluster(group)) => {
                let name = self.face_rename_buf.value.clone();
                self.commit_face_group_name(group, &name, window, cx);
            }
            Some(InputFieldId::FaceReviewName) => self.cancel_face_queue_naming(),
            Some(InputFieldId::ExpandedFaceSearch) => self.active_input = None,
            _ => {}
        }
    }

    // ── Toolbar (F18) ───────────────────────────────────────────────────────────────────────

    fn render_face_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected_face_detections.len();
        let sports = self.face_db.swift.active_lens.as_deref() == Some(crate::jersey_data::SPORTS_LENS);
        let roster = self.sports.match_roster.as_ref().filter(|r| r.is_ready());
        let match_button =
            match (roster, sports) {
                (Some(roster), _) => Some(
                    small_button(
                        "face-match-setup".into(),
                        &format!("🏟 {}", crate::match_setup::match_label(roster)),
                        false,
                    )
                    .tooltip(make_tooltip(tr!("Match setup: teams, sheets and shirt colours"))),
                ),
                (None, true) => Some(small_button("face-match-setup".into(), tr!("Match Setup…"), true).tooltip(
                    make_tooltip(tr!("Assign a team (or create one) to resolve jersey numbers into player names")),
                )),
                // The team sheets also name faces (the 1–9 slots), so the setup is in the Face lens
                // too. Most Face-lens folders are no match; no call to action there.
                (None, false) => Some(small_button("face-match-setup".into(), tr!("Match Setup…"), false).tooltip(
                    make_tooltip(tr!("Choose the teams: their players come first when naming faces")),
                )),
            }
            .map(|b| b.on_click(cx.listener(|app, _, _, cx| app.open_match_setup(cx))));
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(14.0))
            .py(px(8.0))
            .bg(rgb(BG_SIDEBAR))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .children(self.render_face_lens_picker(cx))
            .child(
                icon_button("face-new-group".into(), icons::PLUS_SMALL, false)
                    .tooltip(make_tooltip(tr!("New group from the selected faces")))
                    .when(selected == 0, |d| d.opacity(0.4))
                    .on_click(cx.listener(|app, _, _, cx| {
                        let faces: Vec<FaceId> = app.selected_face_detections.iter().copied().collect();
                        app.new_face_group_from(faces, false, cx);
                    })),
            )
            .child(
                div()
                    .id("face-sort")
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .text_size(px(12.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .tooltip(make_tooltip(&tr!("Sort groups (%@)", self.face_ws.sort_mode.label())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, e: &MouseDownEvent, _, cx| {
                            let mode = app.face_ws.sort_mode;
                            app.face_ws.menu = Some(FaceMenu {
                                position: e.position,
                                entries: GroupSortMode::ALL
                                    .iter()
                                    .map(|m| {
                                        FaceMenuEntry::item(m.label(), FaceMenuAction::Sort(*m)).checked(*m == mode)
                                    })
                                    .collect(),
                            });
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child("↑↓"),
            )
            .when(selected > 0, |d| {
                d.child(
                    div()
                        .id("face-delete-selection")
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .on_click(cx.listener(|app, _, window, cx| app.confirm_delete_face_selection(window, cx)))
                        .child(icons::icon(icons::TRASH, 11.0, TEXT_SECONDARY))
                        .child(tr!("Delete %lld", selected)),
                )
            })
            .child(div().flex_1())
            .children(match_button)
            .child(
                icon_button("face-more".into(), icons::FACE_MORE, false)
                    .tooltip(make_tooltip(tr!("Rescan, scan jerseys, or delete face or jersey data")))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, e: &MouseDownEvent, _, cx| {
                            app.face_ws.menu = Some(FaceMenu {
                                position: e.position,
                                entries: app.face_more_menu(),
                            });
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(self.render_write_names_button(super::face_write_names::WriteNamesStyle::Toolbar, cx))
            .child(
                icon_button("face-close".into(), icons::CLOSE_X, false)
                    .tooltip(make_tooltip(tr!("Close face management")))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.set_main_view_mode(ViewMode::Browser);
                        cx.notify();
                    })),
            )
    }

    fn face_more_menu(&self) -> Vec<FaceMenuEntry> {
        let scanning = self.is_scanning_faces || self.sports.jersey_pass.is_some();
        let has_folder = self.current_dir.is_some();
        let kp = !self.known_people.people.is_empty();
        let has_jerseys = self.folder_has_jersey_data();
        let sports = self.sports_lens_active();
        let ready = self.sports.match_roster.as_ref().is_some_and(|r| r.is_ready());
        let mut entries = Vec::new();
        if sports && ready {
            entries.push(
                FaceMenuEntry::item(tr!("Resolve Names"), Self::jersey_menu(JerseyMenuAction::ResolveNames))
                    .tooltip(tr!("Resolve numbers into player names; nothing is written until you confirm each claim")),
            );
            entries.push(FaceMenuEntry::Separator);
        }
        entries.extend([
            FaceMenuEntry::item(tr!("Rescan Faces (Force Full)"), FaceMenuAction::RescanFaces)
                .enabled(has_folder && !scanning),
            FaceMenuEntry::item(tr!("Scan Jerseys Only"), FaceMenuAction::ScanJerseys)
                .enabled(has_folder && !scanning && self.can_add_jersey_numbers()),
            FaceMenuEntry::item(
                tr!("Scan Faces + Jerseys"),
                FaceMenuAction::ScanFacesAndJerseys { force_full: false },
            )
            .enabled(has_folder && !scanning),
            FaceMenuEntry::item(
                tr!("Rescan Faces + Jerseys (Force Full)"),
                FaceMenuAction::ScanFacesAndJerseys { force_full: true },
            )
            .enabled(has_folder && !scanning),
            FaceMenuEntry::Separator,
            FaceMenuEntry::item(tr!("Delete Jersey Data…"), Self::jersey_menu(JerseyMenuAction::DeleteJerseyData))
                .destructive()
                .enabled(has_folder && !scanning && has_jerseys),
            FaceMenuEntry::item(
                if has_jerseys {
                    tr!("Delete Face & Jersey Data…")
                } else {
                    tr!("Delete Face Data…")
                },
                FaceMenuAction::DeleteAllFaceData,
            )
            .destructive()
            .enabled(has_folder && !scanning),
            FaceMenuEntry::Separator,
            FaceMenuEntry::item(tr!("Match Known People"), FaceMenuAction::MatchKnownPeople).enabled(kp && !scanning),
            FaceMenuEntry::item(tr!("Apply All Names to Metadata (L→R)"), FaceMenuAction::ApplyAllNames).enabled(!scanning),
            FaceMenuEntry::item(tr!("Known People…"), FaceMenuAction::OpenKnownPeople),
            FaceMenuEntry::item(tr!("Teams"), FaceMenuAction::OpenTeams),
            FaceMenuEntry::item(tr!("Browser"), FaceMenuAction::OpenBrowser),
        ]);
        if sports && has_jerseys {
            entries.push(FaceMenuEntry::Separator);
            entries.push(
                FaceMenuEntry::item(tr!("Merge Groups by Jersey Number"), Self::jersey_menu(JerseyMenuAction::MergeByNumbers))
                    .enabled(!scanning)
                    .tooltip(tr!("Merge groups whose faces agree on one jersey number and shirt colour; named groups keep their name")),
            );
        }
        entries
    }

    /// "Scanning faces (x/y) — you can name, merge, and organize groups while it runs." + Stop.
    fn render_face_scan_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !(self.is_scanning_faces && self.face_scan_dir == self.current_dir) {
            return None;
        }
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
                .child(div().flex_1().child(tr!(
                    "Scanning faces (%@) — you can name, merge, and organize groups while it runs.",
                    format!("{}/{}", self.face_scan_done, self.face_scan_total)
                )))
                .child(
                    small_button("face-scan-stop".into(), tr!("Stop"), false).on_click(cx.listener(|app, _, _, cx| {
                        app.face_scan_cancel.store(true, Ordering::Relaxed);
                        cx.notify();
                    })),
                ),
        )
    }

    /// The old overview's filter tabs and search (Rust extras), the sharpness filter and its
    /// hint.
    fn render_face_filter_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = self.active_input == Some(InputFieldId::ExpandedFaceSearch);
        let q = self.face_min_quality;
        let sharpness = if q <= 0.0 { tr!("Off").to_string() } else { format!("{q:.2}") };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(14.0))
            .py(px(5.0))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .flex()
                    .gap(px(2.0))
                    .children(FaceGroupFilter::ALL.into_iter().map(|filter| {
                        let label = filter.label();
                        let active = self.expanded_face_filter == filter;
                        div()
                            .id(SharedString::from(format!("face-tab-{label}")))
                            .px(px(7.0))
                            .py(px(1.5))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_size(px(10.5))
                            .when(active, |d| d.bg(rgb(BG_CARD)).text_color(rgb(TEXT_PRIMARY)))
                            .when(!active, |d| {
                                d.text_color(rgb(TEXT_SECONDARY)).hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.expanded_face_filter = filter;
                                cx.notify();
                            }))
                            .child(tr(label))
                    })),
            )
            .child(
                div()
                    .id("face-search")
                    .w(px(150.0))
                    .h(px(20.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .rounded(px(4.0))
                    .bg(rgb(BG_INPUT))
                    .border_1()
                    .border_color(if searching {
                        rgb(ACCENT_BLUE)
                    } else {
                        rgb(BORDER_SUBTLE)
                    })
                    .text_size(px(11.0))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, _, cx| {
                            app.active_input = Some(InputFieldId::ExpandedFaceSearch);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(icons::icon(icons::SEARCH, 10.0, TEXT_MUTED))
                    .child(if self.expanded_face_search.value.is_empty() && !searching {
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .child(tr!("Search groups"))
                            .into_any_element()
                    } else {
                        div()
                            .truncate()
                            .child(self.expanded_face_search.display_with_caret(searching))
                            .into_any_element()
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr!("Sharpness filter")),
            )
            .child(self.render_sharpness_slider(cx))
            .child(
                div()
                    .w(px(30.0))
                    .text_size(px(10.5))
                    .font_family("Menlo")
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(sharpness),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("Hover a face for more of the photo · double-click or Space to open it")),
            )
    }

    /// 0…0.5 in steps of 0.01 (`displayQualityThreshold`).
    fn render_sharpness_slider(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const WIDTH: f32 = 110.0;
        let fraction = (self.face_min_quality / 0.5).clamp(0.0, 1.0);
        let set = |app: &mut PhotoApp, x: Pixels, cx: &mut Context<PhotoApp>| {
            let Some(bounds) = app.face_ws.slider_bounds.get() else {
                return;
            };
            let left = f32::from(bounds.origin.x);
            let v = (((f32::from(x) - left) / WIDTH).clamp(0.0, 1.0) * 0.5 * 100.0).round() / 100.0;
            app.set_face_min_quality(v);
            cx.notify();
        };
        let cell = self.face_ws.slider_bounds.clone();
        div()
            .id("face-sharpness")
            .relative()
            .w(px(WIDTH))
            .h(px(14.0))
            .cursor_pointer()
            .child(
                canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .left_0()
                    .w(px(WIDTH))
                    .h(px(2.0))
                    .rounded_full()
                    .bg(rgb(BORDER_SUBTLE)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .left_0()
                    .w(px(WIDTH * fraction))
                    .h(px(2.0))
                    .rounded_full()
                    .bg(rgb(ACCENT_BLUE)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(1.0))
                    .left(px(WIDTH * fraction - 6.0))
                    .size(px(12.0))
                    .rounded_full()
                    .bg(rgb(0xe5e7eb)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                    app.face_ws.slider_drag = true;
                    set(app, e.position.x, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(move |app, e: &MouseMoveEvent, _, cx| {
                if app.face_ws.slider_drag && e.dragging() {
                    set(app, e.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _, _, _| app.face_ws.slider_drag = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|app, _, _, _| app.face_ws.slider_drag = false),
            )
    }

    // ── Priority strip (F13) ────────────────────────────────────────────────────────────────

    fn render_face_priority_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let slots = self.prioritized_folder_slots();
        let target_face = self.face_preview_target();
        let target_group = target_face.and_then(|f| self.face_card_group(f));
        let group = target_group.and_then(|g| self.face_db.cluster(g));
        let group_name = group.and_then(|g| g.name.clone()).filter(|n| !n.trim().is_empty());
        let target_unnamed = group.is_some() && group_name.is_none();
        let face_count = target_group
            .and_then(|g| self.face_ws.cards.iter().find(|c| c.id == CardId::Group(g)))
            .map(|c| c.faces.len())
            .unwrap_or(0);
        let label: AnyElement = match (target_group, &group_name) {
            (Some(g), Some(name)) => {
                let undo = self
                    .face_ws
                    .last_quick_naming
                    .as_ref()
                    .is_some_and(|(lg, ln)| *lg == g && ln == name);
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(name.clone()))
                    .child(if undo {
                        small_button("face-strip-undo".into(), tr!("Undo"), false)
                            .tooltip(make_tooltip(tr!("Make this group unnamed again")))
                            .on_click(cx.listener(move |app, _, _, cx| app.reset_face_group_name(g, cx)))
                            .into_any_element()
                    } else {
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .child(tr!("already named"))
                            .into_any_element()
                    })
                    .into_any_element()
            }
            (Some(_), None) => div()
                .child(if face_count == 1 {
                    tr!("Name this person (1 face):").to_string()
                } else {
                    tr!("Name this person (%lld faces):", face_count)
                })
                .into_any_element(),
            (None, _) => div()
                .text_color(rgb(TEXT_MUTED))
                .child(tr!("Select a face to name its group:"))
                .into_any_element(),
        };
        let assigned: HashSet<String> = self
            .face_db
            .clusters
            .iter()
            .filter_map(|c| c.name.as_deref())
            .map(normalize_person_key)
            .collect();
        let visible = crate::inline_mentions::MentionSlot::visible(&slots, 20);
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
            .child(self.review_thumb(target_face, 22.0))
            .child(label)
            .child(
                div()
                    .id("face-strip-slots")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(4.0))
                    .overflow_x_scroll()
                    .children(visible.into_iter().map(|slot| {
                        let name = slot.name.clone();
                        let is_assigned = assigned.contains(&normalize_person_key(&slot.name));
                        let help = if target_unnamed {
                            tr!("Name the selected group %@", name)
                        } else if group_name.is_some() {
                            tr!("The selected group already has a name. Press Return to edit it.").to_string()
                        } else {
                            tr!("Select a face in an unnamed group first").to_string()
                        };
                        let enabled = target_unnamed;
                        div()
                            .id(SharedString::from(format!("face-slot-{}", slot.slot_number)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(rgb(BG_CARD))
                            .when(!enabled, |d| d.opacity(0.45))
                            .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(rgb(BG_CARD_HOVER))))
                            .tooltip(make_tooltip(&help))
                            .child(
                                div()
                                    .px(px(3.0))
                                    .rounded(px(3.0))
                                    .bg(tint(0xffffff, 0.1))
                                    .font_family("Menlo")
                                    .text_size(px(10.0))
                                    .child(slot.slot_number.to_string()),
                            )
                            .child(slot.name.clone())
                            .when_some(slot.roster_tag.clone(), |d, tag| {
                                d.child(div().text_color(rgb(TEXT_MUTED)).child(format!("@{tag}")))
                            })
                            .when(is_assigned, |d| d.child(icons::icon(icons::CHECK, 10.0, ACCENT_GREEN)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(g) = app.face_preview_target().and_then(|f| app.face_card_group(f))
                                    && app
                                        .face_db
                                        .cluster(g)
                                        .is_some_and(|c| c.name.as_deref().is_none_or(|n| n.trim().is_empty()))
                                {
                                    app.name_face_group_quick(g, &name, cx);
                                }
                            }))
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("1–9 names it, then moves on · ↵ edits name")),
            )
    }

    // ── Grid (F9) ───────────────────────────────────────────────────────────────────────────

    fn render_face_grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = &self.face_ws;
        let layout = ws.layout.clone();
        let cards = ws.cards.clone();
        let view = ws.grid_scroll.bounds();
        let view_h = f32::from(view.size.height).max(900.0);
        let top = -f32::from(ws.grid_scroll.offset().y) - OVERSCAN;
        let bottom = top + view_h + OVERSCAN * 2.0;
        let origin = point(
            f32::from(view.origin.x),
            f32::from(view.origin.y) + f32::from(ws.grid_scroll.offset().y),
        );
        let mut drawn: Vec<AnyElement> = Vec::new();
        for (i, (card, rect)) in cards.iter().zip(layout.rects.iter()).enumerate() {
            if rect.intersects_rows(top, bottom) {
                drawn.push(self.render_face_card(i, card, *rect, origin, cx));
            }
        }
        let total_faces: usize = cards.iter().map(|c| c.faces.len()).sum();
        let groups = cards.iter().filter(|c| c.id != CardId::NewGroup).count();
        let selected = self.selected_face_detections.len();
        let empty = cards.is_empty().then(|| {
            div()
                .absolute()
                .top(px(60.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .text_size(px(12.0))
                .text_color(rgb(TEXT_MUTED))
                .child(if self.face_db.detections.is_empty() {
                    tr!("No faces yet. Use More › Rescan Faces to scan this folder.")
                } else {
                    tr!("No face groups match the filter.")
                })
        });
        let cards_for_bg = cards.clone();
        let layout_for_bg = layout.clone();
        div()
            .id("face-grid")
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .bg(rgb(BG_CANVAS))
            .child(
                div()
                    .id("face-grid-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&ws.grid_scroll)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                            app.face_ws.keyboard_area = FaceKeyboardArea::Faces;
                            app.face_ws.menu = None;
                            let b = app.face_ws.grid_scroll.bounds();
                            let x = f32::from(e.position.x - b.origin.x);
                            let y = f32::from(e.position.y - b.origin.y - app.face_ws.grid_scroll.offset().y);
                            let on_card = layout_for_bg
                                .rects
                                .iter()
                                .zip(cards_for_bg.iter())
                                .any(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.max_y());
                            if !on_card {
                                app.selected_face_detections.clear();
                                app.face_ws.focused_face = None;
                            }
                            cx.notify();
                        }),
                    )
                    .child(div().relative().w_full().h(px(layout.content_height)).children(drawn)),
            )
            .children(empty)
            .child(
                div()
                    .absolute()
                    .left(px(10.0))
                    .bottom(px(10.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(tint(0x1c1c1f, 0.85))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .flex()
                    .gap(px(8.0))
                    .text_size(px(10.5))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(match (total_faces, groups) {
                        (1, 1) => tr!("1 face in 1 group").to_string(),
                        (n, 1) => tr!("%lld faces in 1 group", n),
                        (n, g) => tr!("%lld faces in %lld groups", n, g),
                    })
                    .when(selected > 0, |d| {
                        d.child(
                            div()
                                .text_color(rgb(ACCENT_BLUE))
                                .child(if selected == 1 {
                                    tr!("1 face selected").to_string()
                                } else {
                                    tr!("%lld faces selected", selected)
                                }),
                        )
                    }),
            )
    }

    fn render_face_card(
        &self,
        index: usize,
        card: &GridCard,
        rect: grid::CardRect,
        origin: Point<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ws = &self.face_ws;
        if card.id == CardId::NewGroup {
            return self.render_new_group_card(card, rect);
        }
        let group_id = card.id.group();
        let cluster = group_id.and_then(|g| self.face_db.cluster(g));
        let is_unmatched = card.is_unmatched();
        let is_target = grid::card_is_review_target(card, ws.review_target.as_ref(), &self.face_db);
        let active = card.faces.iter().any(|f| self.selected_face_detections.contains(f));
        let queue_has_keys = ws.keyboard_area == FaceKeyboardArea::Queue;
        let (border_color, border_w) = if is_target {
            (rgb(YELLOW), 3.0)
        } else if active {
            (tint(ACCENT_BLUE, if queue_has_keys { 0.35 } else { 0.8 }), 2.0)
        } else {
            (tint(0xffffff, 0.12), 1.0)
        };
        let name = if is_unmatched {
            tr!("Unmatched Faces").to_string()
        } else {
            card.name.clone().unwrap_or_else(|| tr!("Unnamed").to_string())
        };
        let name_color = if is_unmatched {
            rgb(TEXT_MUTED)
        } else if card.name.is_some() {
            rgb(TEXT_PRIMARY)
        } else {
            rgb(TEXT_SECONDARY)
        };
        let editing = group_id.is_some_and(|g| self.active_input == Some(InputFieldId::RenameFaceCluster(g)));
        let note = if is_target {
            ws.review_target.as_ref().and_then(|t| t.note()).map(str::to_string)
        } else {
            None
        };
        let card_key = match card.id {
            CardId::Group(g) => g.to_string(),
            CardId::Unmatched => "unmatched".to_string(),
            CardId::NewGroup => "new".to_string(),
        };

        // Header.
        let name_el: AnyElement = if editing {
            let field = InputFieldId::RenameFaceCluster(group_id.unwrap_or_default());
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(SharedString::from(format!("face-card-name-edit-{card_key}")))
                        .h(px(22.0))
                        .px(px(6.0))
                        .flex()
                        .items_center()
                        .rounded(px(4.0))
                        .bg(rgb(BG_INPUT))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .text_size(px(13.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(if self.face_rename_buf.value.is_empty() {
                            div()
                                .flex()
                                .child(self.face_rename_buf.display_with_caret(true))
                                .child(div().text_color(rgb(TEXT_MUTED)).child(tr!("Name")))
                                .into_any_element()
                        } else {
                            div()
                                .truncate()
                                .child(self.face_rename_buf.display_with_caret(true))
                                .into_any_element()
                        }),
                )
                .children(self.render_name_suggestions(field, &self.face_rename_buf.value, group_id, cx))
                .into_any_element()
        } else {
            let rename_group = group_id;
            div()
                .id(SharedString::from(format!("face-card-name-{card_key}")))
                .min_w_0()
                .truncate()
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(name_color)
                .when(!is_unmatched, |d| d.cursor_text())
                .on_click(cx.listener(move |app, e: &gpui::ClickEvent, _, cx| {
                    if e.click_count() >= 2
                        && let Some(g) = rename_group
                    {
                        app.begin_face_group_rename(g);
                        cx.notify();
                    }
                }))
                .child(name)
                .into_any_element()
        };
        let menu_group = group_id;
        let number_badge = group_id
            .filter(|_| !is_unmatched)
            .and_then(|g| Some(self.render_number_badge(g, self.group_number(g)?, card.name.is_some(), cx)));
        let count_help = (!card.numbers.is_empty()).then(|| {
            let faces = card.faces.len();
            if faces == 1 {
                tr!("1 face and %lld by jersey number only", card.numbers.len())
            } else {
                tr!("%lld faces and %lld by jersey number only", faces, card.numbers.len())
            }
        });
        let header = div()
            .id(SharedString::from(format!("face-card-header-{card_key}")))
            .absolute()
            .top_0()
            .left_0()
            .w(px(rect.w))
            .h(px(grid::CARD_HEADER))
            .px(px(grid::CARD_PADDING))
            .flex()
            .items_center()
            .gap(px(6.0))
            .children(number_badge)
            .child(name_el)
            .when(!editing, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("face-card-count-{card_key}")))
                        .flex_none()
                        .px(px(6.0))
                        .rounded_full()
                        .bg(tint(0xffffff, 0.1))
                        .text_size(px(10.5))
                        .text_color(rgb(TEXT_SECONDARY))
                        .when_some(count_help, |d, help| d.tooltip(make_tooltip(&help)))
                        .child(card.tile_count().to_string()),
                )
            })
            .when(card.ignored, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("face-card-excluded-{card_key}")))
                        .flex_none()
                        .text_size(px(10.0))
                        .text_color(rgb(TEXT_MUTED))
                        .tooltip(make_tooltip(tr!("Not written to Person Shown")))
                        .child(icons::icon(icons::EYE_OFF, 11.0, TEXT_MUTED)),
                )
            })
            .when_some(note, |d, note| {
                d.child(
                    div()
                        .id(SharedString::from(format!("face-card-note-{card_key}")))
                        .flex_none()
                        .px(px(6.0))
                        .rounded_full()
                        .bg(rgb(YELLOW))
                        .text_size(px(11.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(0x000000))
                        .tooltip(make_tooltip(
                            tr!("What a Yes in the review queue does to this group"),
                        ))
                        .child(note),
                )
            })
            .child(div().flex_1())
            .child(
                icon_button(
                    SharedString::from(format!("face-card-menu-{card_key}")),
                    icons::FACE_MORE,
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                        app.face_ws.menu = Some(FaceMenu {
                            position: e.position,
                            entries: app.face_header_menu(menu_group),
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
            );
        let header = match (group_id, cluster) {
            (Some(g), Some(c)) if !is_unmatched && !editing => {
                let drag = FaceDrag {
                    faces: c.face_ids.clone(),
                    group: Some(g),
                    image: self.face_avatars.get(&g).cloned(),
                };
                header.on_drag(drag, |drag, offset, _, cx| {
                    let (image, count) = (drag.image.clone(), drag.faces.len());
                    cx.new(|_| FaceDragPreview { image, count, offset })
                })
            }
            _ => header,
        };

        // Tiles.
        let shown = card.displayed_faces(&ws.expanded);
        let mut tiles: Vec<AnyElement> = Vec::with_capacity(shown.len());
        let rep = cluster.and_then(|c| c.representative_face_id);
        for (ti, face) in shown.iter().enumerate() {
            let (tx, ty) = grid::tile_origin(ti, rect.w);
            let anchor = point(px(origin.x + rect.x + tx + grid::FACE_TILE), px(origin.y + rect.y + ty));
            tiles.push(self.render_face_tile(*face, tx, ty, anchor, cx));
        }
        if let Some(g) = group_id {
            for (ni, id) in card.displayed_numbers(&ws.expanded).iter().enumerate() {
                let Some(detection) = self.tile_number(id) else { continue };
                let (tx, ty) = grid::tile_origin(shown.len() + ni, rect.w);
                tiles.push(self.render_number_tile(&detection, g, tx, ty, cx));
            }
        }

        // Button row: Show more / less, Set as Key Art.
        let hidden = card.hidden_count(&ws.expanded);
        let expanded = card.is_expanded(&ws.expanded);
        let show_toggle = !is_unmatched && (hidden > 0 || (expanded && card.tile_count() > grid::MAX_VISIBLE_FACES));
        let selected_here: Vec<FaceId> = card
            .faces
            .iter()
            .copied()
            .filter(|f| self.selected_face_detections.contains(f))
            .collect();
        let key_art = (!is_unmatched && selected_here.len() == 1 && rep != Some(selected_here[0]))
            .then(|| (group_id, selected_here[0]));
        let button_row = (show_toggle || key_art.is_some()).then(|| {
            let toggle_group = group_id;
            div()
                .absolute()
                .left(px(grid::CARD_PADDING))
                .bottom(px(grid::CARD_BOTTOM_PADDING))
                .h(px(grid::CARD_BUTTON_ROW - 6.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .when(show_toggle, |d| {
                    d.child(
                        small_button(
                            SharedString::from(format!("face-card-more-{card_key}")),
                            &if hidden > 0 {
                                tr!("Show %lld more ▾", hidden)
                            } else {
                                tr!("Show less ▴").to_string()
                            },
                            false,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(g) = toggle_group
                                && !app.face_ws.expanded.remove(&g)
                            {
                                app.face_ws.expanded.insert(g);
                            }
                            cx.notify();
                        })),
                    )
                })
                .when_some(key_art, |d, (g, face)| {
                    d.child(
                        small_button(
                            SharedString::from(format!("face-card-keyart-{card_key}")),
                            tr!("Set as Key Art"),
                            false,
                        )
                        .tooltip(make_tooltip(tr!("Use selected face as the group thumbnail")))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            if let Some(g) = g {
                                app.run_face_menu_action(FaceMenuAction::SetKeyArt(g, face), window, cx);
                            }
                        })),
                    )
                })
        });

        let drop_group = group_id;
        let mut el = div()
            .id(SharedString::from(format!("face-card-{index}-{card_key}")))
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .rounded(px(10.0))
            .bg(if is_unmatched { tint(BG_CARD, 0.5) } else { rgb(BG_CARD) })
            .border(px(border_w))
            .border_color(border_color)
            .when(is_unmatched, |d| d.border_dashed())
            .drag_over::<FaceDrag>(|style, _, _, _| style.border_color(rgb(ACCENT_BLUE)).bg(tint(ACCENT_BLUE, 0.12)))
            .on_drop(cx.listener(move |app, drag: &FaceDrag, _, cx| {
                app.drop_on_face_card(drag, drop_group, cx);
            }))
            .child(header)
            .children(tiles)
            .children(button_row);
        if is_unmatched {
            el = el.border_color(if is_target { rgb(YELLOW) } else { tint(0xffffff, 0.25) });
        }
        el.into_any_element()
    }

    /// The review queue's new group, where it will appear (`NewGroupCard`).
    fn render_new_group_card(&self, card: &GridCard, rect: grid::CardRect) -> AnyElement {
        let name = card.name.clone().unwrap_or_default();
        let face = self
            .face_ws
            .review_target
            .as_ref()
            .and_then(|t| t.new_group())
            .map(|(_, f)| f);
        div()
            .id("face-card-new-group")
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .rounded(px(10.0))
            .bg(tint(YELLOW, 0.06))
            .border(px(3.0))
            .border_dashed()
            .border_color(rgb(YELLOW))
            .px(px(12.0))
            .pt(px(10.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .tooltip(make_tooltip(&tr!("Confirming the number puts this face in a new group named %@.", name)))
            .child(
                div()
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .rounded_full()
                            .bg(rgb(YELLOW))
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0x000000))
                            .child(tr!("New group")),
                    ),
            )
            .child(self.review_thumb(face, grid::FACE_TILE))
            .into_any_element()
    }

    fn render_face_tile(
        &self,
        face: FaceId,
        x: f32,
        y: f32,
        anchor: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected_face_detections.contains(&face);
        let focused = self.face_ws.focused_face == Some(face);
        let doubt = self.face_match_doubt(face);
        // No plain "double-click to preview" tooltip: it opened over the hover loupe and hid
        // it. A doubt still explains itself, since nothing else on the thumbnail says why
        // (SwiftUI PR #191).
        let tooltip = doubt.map(|d| tr!("%@\nRight-click if it’s right.", d.explanation()));
        let queue_has_keys = self.face_ws.keyboard_area == FaceKeyboardArea::Queue;
        let image = self.face_thumb(face);
        let drag_faces: Vec<FaceId> = if selected {
            self.selected_face_detections.iter().copied().collect()
        } else {
            vec![face]
        };
        let drag = FaceDrag {
            faces: drag_faces,
            group: None,
            image: image.clone(),
        };
        div()
            .id(SharedString::from(format!("face-tile-{face}")))
            .absolute()
            .left(px(x))
            .top(px(y))
            .size(px(grid::FACE_TILE))
            .rounded(px(4.0))
            .overflow_hidden()
            .bg(tint(0xffffff, 0.05))
            .when(selected, |d| {
                d.border(px(3.0))
                    .border_color(tint(ACCENT_BLUE, if queue_has_keys { 0.35 } else { 1.0 }))
            })
            .when(!selected && focused, |d| {
                d.border(px(1.0)).border_color(tint(ACCENT_BLUE, 0.6))
            })
            .when_some(tooltip, |d, tooltip| d.tooltip(make_tooltip(tooltip)))
            .child(match image {
                Some(image) => img(image).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                None => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::icon(icons::PERSON_PLUS, 22.0, TEXT_MUTED))
                    .into_any_element(),
            })
            .when(doubt.is_some(), |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(3.0))
                        .bottom(px(2.0))
                        .text_size(px(13.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(ORANGE))
                        .child("?"),
                )
            })
            .on_hover(cx.listener(move |app, hovered: &bool, _, cx| app.face_tile_hovered(face, *hovered, anchor, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, e: &MouseDownEvent, window, cx| {
                    app.face_ws.menu = None;
                    if e.click_count >= 2 {
                        app.open_face_photo(face, window, cx);
                        return;
                    }
                    let toggle = if cfg!(target_os = "macos") {
                        e.modifiers.platform
                    } else {
                        e.modifiers.control
                    };
                    app.click_face_tile(face, toggle, e.modifiers.shift);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                    app.face_ws.hover = None;
                    app.face_ws.keyboard_area = FaceKeyboardArea::Faces;
                    app.face_ws.menu = Some(FaceMenu {
                        position: e.position,
                        entries: app.face_tile_menu(face),
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_drag(drag, |drag, offset, _, cx| {
                let (image, count) = (drag.image.clone(), drag.faces.len());
                cx.new(|_| FaceDragPreview { image, count, offset })
            })
            .into_any_element()
    }

    /// Dropping faces moves them; dropping a group header merges it into the card's group.
    fn drop_on_face_card(&mut self, drag: &FaceDrag, target: Option<GroupId>, cx: &mut Context<Self>) {
        match (drag.group, target) {
            (Some(source), Some(target)) if source != target => {
                self.face_db.merge_clusters(source, target);
                self.save_face_db_logged();
            }
            (Some(_), _) => {}
            (None, Some(target)) => {
                if self.face_db.move_detections_to_cluster(&drag.faces, target) > 0 {
                    self.save_face_db_logged();
                }
            }
            (None, None) => {
                if self.face_db.move_to_unmatched(&drag.faces) {
                    self.save_face_db_logged();
                }
            }
        }
        cx.notify();
    }

    // ── Menus (§1.12) ───────────────────────────────────────────────────────────────────────

    /// A face tile's menu; it acts on the selection when the face is part of it.
    fn face_tile_menu(&self, face: FaceId) -> Vec<FaceMenuEntry> {
        let targets = grid::menu_targets(&self.selected_face_detections, face);
        let n = targets.len();
        let group = self.face_card_group(face);
        let cluster = group.and_then(|g| self.face_db.cluster(g));
        let is_unmatched = group.is_none();
        let doubtful: Vec<FaceId> = targets
            .iter()
            .copied()
            .filter(|f| self.face_match_doubt(*f).is_some())
            .collect();
        let mut entries = vec![FaceMenuEntry::item(tr!("Preview Photo"), FaceMenuAction::PreviewPhoto(face))];
        if !doubtful.is_empty() {
            let title = if doubtful.len() > 1 {
                tr!("These %lld Matches Are Right", doubtful.len())
            } else {
                tr!("This Match Is Right").to_string()
            };
            entries.push(FaceMenuEntry::item(
                title,
                FaceMenuAction::ConfirmMatches(doubtful.clone()),
            ));
        }
        if let (Some(g), Some(c)) = (group, cluster) {
            let name = c.name.as_deref().unwrap_or("").trim().to_string();
            let reject: Vec<FaceId> = if name.is_empty() {
                doubtful.clone()
            } else {
                targets.clone()
            };
            if !reject.is_empty() {
                let title = match (name.is_empty(), reject.len() > 1) {
                    (true, true) => tr!("These %lld Are Someone Else", reject.len()),
                    (true, false) => tr!("Not This Person").to_string(),
                    (false, true) => tr!("These %lld Are Not %@", reject.len(), name),
                    (false, false) => tr!("Not %@", name),
                };
                entries.push(FaceMenuEntry::item(title, FaceMenuAction::RejectFaces(reject, g)));
            }
            if c.representative_face_id != Some(face) {
                entries.push(FaceMenuEntry::item(
                    tr!("Set as Key Art"),
                    FaceMenuAction::SetKeyArt(g, face),
                ));
            }
        }
        if cluster.is_some_and(|c| c.face_ids.len() > 1) || is_unmatched {
            let (a, b) = if n > 1 {
                (
                    tr!("Move %lld to New Group", n),
                    tr!("Move %lld to New Group and Name…", n),
                )
            } else {
                (
                    tr!("Move to New Group").to_string(),
                    tr!("Move to New Group and Name…").to_string(),
                )
            };
            entries.push(FaceMenuEntry::item(
                a,
                FaceMenuAction::MoveToNewGroup {
                    faces: targets.clone(),
                    and_name: false,
                },
            ));
            entries.push(FaceMenuEntry::item(
                b,
                FaceMenuAction::MoveToNewGroup {
                    faces: targets.clone(),
                    and_name: true,
                },
            ));
        }
        if n > 1 {
            entries.push(FaceMenuEntry::item(
                tr!("Add %lld to Separate Groups", n),
                FaceMenuAction::SeparateGroups(targets.clone()),
            ));
        }
        if !is_unmatched {
            entries.push(FaceMenuEntry::item(tr!("Ungroup"), FaceMenuAction::Ungroup(targets.clone())));
        }
        entries.push(FaceMenuEntry::Separator);
        entries.push(FaceMenuEntry::item(
            tr!("Delete Face Data"),
            FaceMenuAction::DeleteFaces(targets),
        ));
        entries
    }

    /// A group header's menu (`buildContextMenu`); Unmatched only splits.
    fn face_header_menu(&self, group: Option<GroupId>) -> Vec<FaceMenuEntry> {
        let Some(g) = group else {
            let faces = self
                .face_ws
                .cards
                .iter()
                .find(|c| c.is_unmatched())
                .map(|c| c.faces.len())
                .unwrap_or(0);
            return vec![
                FaceMenuEntry::item(tr!("Add All Faces to Separate Groups"), FaceMenuAction::SplitAllUnmatched)
                    .enabled(faces > 0),
            ];
        };
        let Some(c) = self.face_db.cluster(g) else {
            return Vec::new();
        };
        let scanning = self.is_scanning_faces && self.face_scan_dir == self.current_dir;
        let named = c.name.is_some();
        let visible_faces = self
            .face_ws
            .cards
            .iter()
            .find(|card| card.id == CardId::Group(g))
            .map(|card| card.faces.len())
            .unwrap_or(0);
        let mut entries = vec![FaceMenuEntry::item(tr!("Rename"), FaceMenuAction::Rename(g))];
        if named {
            entries.push(
                FaceMenuEntry::item(tr!("Reset to Unnamed"), FaceMenuAction::ResetName(g)).tooltip(
                    tr!("Clear this group's name and identity link. Previously applied photo metadata is unchanged."),
                ),
            );
        }
        entries.extend(self.sports_header_entries(g));
        entries.push(FaceMenuEntry::item(
            if c.ignored {
                tr!("Include in Person Shown")
            } else {
                tr!("Exclude Referee / Non-player")
            },
            if self.sports_lens_active() {
                Self::jersey_menu(JerseyMenuAction::SetExcluded { group: g, excluded: !c.ignored })
            } else {
                FaceMenuAction::ToggleExcluded(g)
            },
        ));
        entries.extend(self.remember_player_entry(g));
        if named {
            entries
                .push(FaceMenuEntry::item(tr!("Apply Name to Metadata"), FaceMenuAction::ApplyName(g)).enabled(!scanning));
            entries.push(FaceMenuEntry::item(
                tr!("Add to Known People"),
                FaceMenuAction::AddToKnownPeople(g),
            ));
        }
        entries.push(FaceMenuEntry::item(tr!("Show in Browser"), FaceMenuAction::FilterBrowser(g)));
        entries.push(FaceMenuEntry::item(tr!("Inspect Group…"), FaceMenuAction::Inspect(g)));
        entries.push(FaceMenuEntry::Separator);
        entries.push(FaceMenuEntry::item(tr!("Ungroup All"), FaceMenuAction::UngroupAll(g)).enabled(visible_faces > 1));
        entries.push(FaceMenuEntry::item(
            tr!("Delete Group Faces"),
            FaceMenuAction::DeleteGroupFaces(g),
        ));
        entries.push(
            FaceMenuEntry::item(tr!("Delete Group & Photos"), FaceMenuAction::DeleteGroupAndPhotos(g)).enabled(!scanning),
        );
        entries
    }

    fn render_face_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.face_ws.menu.as_ref()?;
        let items = menu.entries.iter().enumerate().map(|(i, entry)| match entry {
            FaceMenuEntry::Separator => div().my(px(4.0)).h(px(1.0)).bg(rgb(BORDER_SUBTLE)).into_any_element(),
            FaceMenuEntry::Item {
                label,
                action,
                enabled,
                destructive,
                checked,
                tooltip,
            } => {
                let action = action.clone();
                let enabled = *enabled;
                div()
                    .id(SharedString::from(format!("face-menu-item-{i}")))
                    .px(px(10.0))
                    .py(px(3.5))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .text_color(if !enabled {
                        rgb(TEXT_MUTED)
                    } else if *destructive {
                        rgb(0xf87171)
                    } else {
                        rgb(TEXT_PRIMARY)
                    })
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                    })
                    .when_some(tooltip.clone(), |d, t| d.tooltip(make_tooltip(&t)))
                    .child(div().w(px(10.0)).child(if *checked { "✓" } else { "" }))
                    .child(label.clone())
                    .on_click(cx.listener(move |app, _, window, cx| {
                        if enabled {
                            app.run_face_menu_action(action.clone(), window, cx);
                        }
                    }))
                    .into_any_element()
            }
        });
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        div()
                            .id("face-menu")
                            .occlude()
                            .min_w(px(200.0))
                            .p(px(4.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x232328))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .shadow_lg()
                            .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                                app.face_ws.menu = None;
                                cx.notify();
                            }))
                            .children(items),
                    ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    // ── Hover surroundings (F15) ────────────────────────────────────────────────────────────

    /// The face with its hair and shirt, next to the tile (`FaceContextHoverPreview`).
    fn render_face_hover_preview(&self) -> Option<AnyElement> {
        let hover = self.face_ws.hover.as_ref().filter(|h| h.open)?;
        let content = self.render_face_context_preview(hover.face)?;
        Some(
            deferred(
                anchored()
                    .position(hover.anchor + point(px(8.0), px(0.0)))
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        div()
                            .p(px(6.0))
                            .rounded(px(8.0))
                            .bg(rgb(0x232328))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .shadow_lg()
                            .child(content),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The face with its hair and shirt, cut from the photo (`FaceContextHoverPreview`).
    pub(super) fn render_face_context_preview(&self, face: FaceId) -> Option<AnyElement> {
        let d = self.face_db.detection(face)?;
        let content: AnyElement = match self.face_photo_preview(face) {
            Some(preview) => {
                let (pw, ph) = (preview.width as f32, preview.height as f32);
                // `face_context`: x = midX − 1.6w, w = 3.2w, y = minY − 2.4h (Vision), h = 4.2h.
                let b = d.bbox;
                let want_x = b.x + b.w / 2.0 - b.w * 1.6;
                let want_w = b.w * 3.2;
                let want_top = b.y + b.h - b.h * 4.2 + b.h * 2.4; // top edge in top-left coords
                let want_h = b.h * 4.2;
                let x0 = want_x.max(0.0);
                let y0 = want_top.max(0.0);
                let x1 = (want_x + want_w).min(1.0);
                let y1 = (want_top + want_h).min(1.0);
                let (cw, ch) = (((x1 - x0) * pw).max(1.0), ((y1 - y0) * ph).max(1.0));
                let scale = (300.0 / cw).min(380.0 / ch);
                let (vw, vh) = ((cw * scale).round(), (ch * scale).round());
                let face_x = (b.x - x0) * pw * scale;
                let face_y = (b.y - y0) * ph * scale;
                div()
                    .relative()
                    .w(px(vw))
                    .h(px(vh))
                    .rounded(px(6.0))
                    .overflow_hidden()
                    .child(
                        img(preview.image.clone())
                            .absolute()
                            .left(px(-x0 * pw * scale))
                            .top(px(-y0 * ph * scale))
                            .w(px(pw * scale))
                            .h(px(ph * scale)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(face_x))
                            .top(px(face_y))
                            .w(px(b.w * pw * scale))
                            .h(px(b.h * ph * scale))
                            .border(px(1.5))
                            .border_color(tint(YELLOW, 0.8)),
                    )
                    .into_any_element()
            }
            None => div()
                .w(px(200.0))
                .h(px(260.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .text_color(rgb(TEXT_MUTED))
                .child(tr!("Loading…"))
                .into_any_element(),
        };
        Some(content)
    }
}
