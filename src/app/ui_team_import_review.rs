//! Teams › Review Imports (SwiftUI `TeamImportReviewView`, and the pending-imports banner and
//! badge of `TeamsLibraryContent` @ ebe7aff1): teams and updates an AI client sent through MCP
//! while Teams iCloud sync is on wait in [`crate::team_review_queue`] until the user adds,
//! applies or rejects them here.
//!
//! The waiting count is polled every 5 s while the Teams library is open, since the MCP helper
//! (another process) adds requests.

use super::team_emblem_view::{kit_dot_badge, team_category_badge, team_emblem};
use super::ui_match_setup::{small_button, sport_glyph};
use super::*;
use crate::l10n::tr;
use crate::team_review_queue::{
    ProposalKind, QueueError, ReviewedChanges, TeamReviewProposal, TeamReviewQueue, merged_reviewed_update, same_reviewed_content,
};
use crate::teams::Team;
use std::collections::HashSet;
use std::time::Duration;

const POLL_INTERVAL: Duration = Duration::from_secs(5);
const ACCENT_RED: u32 = 0xe5484d;

#[derive(Debug, Default)]
pub(crate) struct TeamImportsState {
    /// Requests waiting for review (SwiftUI `pendingImportCount`).
    pub pending: usize,
    /// Bumped to stop the previous poll loop.
    poll_generation: u64,
    pub review: Option<ReviewSheet>,
}

#[derive(Debug, Default)]
pub(crate) struct ReviewSheet {
    pub requests: Vec<TeamReviewProposal>,
    pub selected: Option<String>,
    pub error: Option<String>,
    /// Requests being decided (SwiftUI `TeamImportReviewCoordinator.active`).
    deciding: HashSet<String>,
}

impl ReviewSheet {
    fn selected(&self) -> Option<&TeamReviewProposal> {
        let id = self.selected.as_deref()?;
        self.requests.iter().find(|p| p.id == id)
    }
}

/// The text for a queue or library failure (SwiftUI shows `localizedDescription`).
fn failure_text(e: &anyhow::Error) -> String {
    if let Some(q) = e.downcast_ref::<QueueError>() {
        return match q {
            QueueError::AlreadyDecided => tr!("This request was already reviewed with a different decision.").to_string(),
            QueueError::StorageUnavailable | QueueError::InvalidRequest => {
                tr!("The Teams storage is unavailable or changed. Refresh the review and try again.").to_string()
            }
        };
    }
    e.to_string()
}

impl PhotoApp {
    // ── Polling ─────────────────────────────────────────────────────────────────────────────

    /// Starts counting waiting imports every 5 s until the Teams library closes.
    pub(crate) fn start_team_imports_polling(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.teams_names.team_imports;
        state.poll_generation = state.poll_generation.wrapping_add(1);
        let generation = state.poll_generation;
        cx.spawn(async move |this, cx| {
            loop {
                let count = cx
                    .background_executor()
                    .spawn(async { TeamReviewQueue::shared().pending_count() })
                    .await;
                let keep_going = this
                    .update(cx, |app, cx| {
                        let state = &mut app.teams_names.team_imports;
                        if state.poll_generation != generation || app.teams_names.sheet.is_none() {
                            return false;
                        }
                        if state.pending != count {
                            state.pending = count;
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
                cx.background_executor().timer(POLL_INTERVAL).await;
            }
        })
        .detach();
    }

    pub(crate) fn stop_team_imports_polling(&mut self) {
        let state = &mut self.teams_names.team_imports;
        state.poll_generation = state.poll_generation.wrapping_add(1);
        state.review = None;
    }

    fn refresh_team_imports_count(&mut self) {
        self.teams_names.team_imports.pending = TeamReviewQueue::shared().pending_count();
    }

    // ── The review sheet ────────────────────────────────────────────────────────────────────

    pub(crate) fn open_team_import_review(&mut self, cx: &mut Context<Self>) {
        self.commit_library_cell();
        self.teams_names.color_picker = None;
        self.teams_names.team_imports.review = Some(ReviewSheet::default());
        self.reload_team_import_review();
        cx.notify();
    }

    pub(crate) fn close_team_import_review(&mut self, cx: &mut Context<Self>) {
        if self.teams_names.team_imports.review.take().is_some() {
            self.refresh_team_imports_count();
            cx.notify();
        }
    }

    pub(crate) fn team_import_review_open(&self) -> bool {
        self.teams_names.team_imports.review.is_some()
    }

    /// SwiftUI `reload()`: read the queue, keep the selection when it's still there.
    fn reload_team_import_review(&mut self) {
        let result = TeamReviewQueue::shared().pending_proposals();
        let Some(sheet) = self.teams_names.team_imports.review.as_mut() else { return };
        sheet.error = None;
        match result {
            Ok(requests) => {
                sheet.requests = requests;
                if !sheet.requests.iter().any(|p| Some(&p.id) == sheet.selected.as_ref()) {
                    sheet.selected = sheet.requests.first().map(|p| p.id.clone());
                }
            }
            Err(e) => {
                sheet.requests.clear();
                sheet.selected = None;
                sheet.error = Some(failure_text(&e));
            }
        }
        self.teams_names.team_imports.pending = self.teams_names.team_imports.review.as_ref().map_or(0, |s| s.requests.len());
    }

    /// Adds, applies or rejects the selected request (SwiftUI `decide(accepted:)`).
    fn decide_team_import(&mut self, accepted: bool, cx: &mut Context<Self>) {
        let Some(sheet) = self.teams_names.team_imports.review.as_mut() else { return };
        let Some(proposal) = sheet.selected().cloned() else { return };
        if !sheet.deciding.insert(proposal.id.clone()) {
            return;
        }
        sheet.error = None;
        let result = self.apply_team_import_decision(&proposal, accepted);
        let Some(sheet) = self.teams_names.team_imports.review.as_mut() else { return };
        sheet.deciding.remove(&proposal.id);
        match result {
            Ok(()) => {
                sheet.requests.retain(|p| p.id != proposal.id);
                sheet.selected = sheet.requests.first().map(|p| p.id.clone());
                self.teams_names.team_imports.pending = sheet.requests.len();
            }
            Err(e) => sheet.error = Some(failure_text(&e)),
        }
        cx.notify();
    }

    /// SwiftUI `TeamImportReviewCoordinator.decide` with `RosterStore.importReviewedTeam` and
    /// `applyReviewedTeamUpdate`.
    fn apply_team_import_decision(&mut self, proposal: &TeamReviewProposal, accepted: bool) -> anyhow::Result<()> {
        let queue = TeamReviewQueue::shared();
        if let Some(decided) = queue.decision(proposal)? {
            return if decided == accepted { Ok(()) } else { Err(QueueError::AlreadyDecided.into()) };
        }
        if accepted {
            let auth = crate::mcp_teams::McpAuthorization::load();
            if !(auth.is_enabled && auth.allows_team_creation) {
                anyhow::bail!(tr!("Enable local automation and Allow team creation and updates in Photo Agent Settings.").to_string());
            }
            match proposal.kind {
                ProposalKind::Create => {
                    let team = &proposal.team;
                    // New imports never overwrite a team or resurrect a deleted one.
                    let tombstoned = self.team_store.tombstoned_ids.iter().any(|id| crate::teams::ids_match(id, &team.id));
                    match self.team_store.team(&team.id) {
                        _ if tombstoned => anyhow::bail!(tr!("A team with this ID already exists or was deleted.").to_string()),
                        Some(saved) if !same_reviewed_content(saved, team) => {
                            anyhow::bail!(tr!("A team with this ID already exists or was deleted.").to_string())
                        }
                        Some(_) => {}
                        None => {
                            self.team_store.teams.push(team.clone());
                            self.team_store.sort_teams();
                            if !self.save_team_library_now() {
                                self.team_store.teams.retain(|t| !crate::teams::ids_match(&t.id, &team.id));
                                anyhow::bail!(self.teams_names.save_error.clone().unwrap_or_default());
                            }
                        }
                    }
                }
                ProposalKind::Update => {
                    let Some(existing) = self.team_store.team(&proposal.team.id).cloned() else {
                        anyhow::bail!(tr!("The team this update is for is no longer in the Teams library.").to_string());
                    };
                    let merged = merged_reviewed_update(&existing, &proposal.team, proposal.changes);
                    if let Some(slot) = self.team_store.team_mut(&existing.id) {
                        *slot = merged;
                    }
                    self.team_store.sort_teams();
                    if !self.save_team_library_now() {
                        if let Some(slot) = self.team_store.team_mut(&existing.id) {
                            *slot = existing;
                        }
                        anyhow::bail!(self.teams_names.save_error.clone().unwrap_or_default());
                    }
                }
            }
        }
        queue.finish(proposal, accepted)
    }

    // ── Library pieces: banner and badge ────────────────────────────────────────────────────

    /// Only while something waits: imports and updates from AI clients to review.
    pub(crate) fn render_pending_imports_banner(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let count = self.teams_names.team_imports.pending;
        if count == 0 {
            return None;
        }
        let text = if count == 1 { tr!("1 team import to review").to_string() } else { tr!("%lld team imports to review", count) };
        Some(
            div()
                .id("tl-pending-imports")
                .mx(px(8.0))
                .mt(px(8.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(7.0))
                .bg(rgba(0x3b82f624))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0x3b82f638)))
                .tooltip(make_tooltip(tr!("Check teams and updates sent by an AI client before they are saved")))
                .on_click(cx.listener(|app, _, _, cx| app.open_team_import_review(cx)))
                .child(div().text_size(px(12.0)).text_color(rgb(ACCENT_BLUE)).child("📥"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(text),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT_BLUE))
                        .child(tr!("Review")),
                )
                .into_any_element(),
        )
    }

    /// The list footer's Review Imports button with the waiting count as a red badge.
    pub(crate) fn render_review_imports_button(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let count = self.teams_names.team_imports.pending;
        let help = if count > 0 {
            tr!("Review %lld team import(s) from AI clients", count)
        } else {
            tr!("Review team imports from AI clients").to_string()
        };
        div()
            .relative()
            .child(
                small_button("tl-review-imports", "📥", true)
                    .when(count > 0, |b| b.border_color(rgb(ACCENT_BLUE)))
                    .tooltip(make_tooltip(help))
                    .on_click(cx.listener(|app, _, _, cx| app.open_team_import_review(cx))),
            )
            .when(count > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-6.0))
                        .right(px(-6.0))
                        .min_w(px(13.0))
                        .h(px(13.0))
                        .px(px(3.0))
                        .rounded_full()
                        .bg(rgb(0xef4444))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(9.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(0xffffff))
                        .child(count.to_string()),
                )
            })
            .into_any_element()
    }

    // ── The review sheet ────────────────────────────────────────────────────────────────────

    pub(crate) fn render_team_import_review(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let sheet = self.teams_names.team_imports.review.as_ref()?;
        let selected = sheet.selected();
        let busy = selected.is_some_and(|p| sheet.deciding.contains(&p.id));

        let list = sheet.requests.iter().map(|proposal| {
            let is_selected = Some(&proposal.id) == sheet.selected.as_ref();
            let id = proposal.id.clone();
            let team = &proposal.team;
            let sport = team.effective_sport();
            div()
                .id(ElementId::Name(format!("tir-row-{}", proposal.id).into()))
                .px_2()
                .py(px(4.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .when(is_selected, |d| d.bg(rgba(0x3b82f640)))
                .when(!is_selected, |d| d.hover(|s| s.bg(rgba(0xffffff0d))))
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(sheet) = app.teams_names.team_imports.review.as_mut() {
                        sheet.selected = Some(id.clone());
                    }
                    cx.notify();
                }))
                .child(div().w(px(16.0)).flex_none().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(sport_glyph(sport)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(12.5)).child(team.name.clone()))
                                .when(proposal.kind == ProposalKind::Update, |d| {
                                    d.child(
                                        div()
                                            .px(px(5.0))
                                            .rounded_full()
                                            .bg(rgba(0x3b82f629))
                                            .text_size(px(9.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(ACCENT_BLUE))
                                            .child(tr!("Update")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!("%lld players · %@", team.members.len(), tr(sport.display_name()))),
                        ),
                )
                .into_any_element()
        });

        let detail = match selected {
            Some(proposal) => self.render_team_import_detail(proposal),
            None => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_size(px(26.0)).text_color(rgb(TEXT_MUTED)).child("👥"))
                .child(div().text_size(px(14.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("No Pending Import")))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr!("Teams and updates submitted by your AI client will appear here for review.")),
                )
                .into_any_element(),
        };

        let cloud = crate::app_paths::SharedLibrary::Teams.icloud_enabled();
        let can_decide = selected.is_some() && !busy;
        let accept_label = if selected.is_some_and(|p| p.kind == ProposalKind::Update) {
            tr!("Apply Update")
        } else {
            tr!("Add Team")
        };

        Some(
            div()
                .id("tir-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000080))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("tir-sheet")
                        .w(px(800.0))
                        .h(px(560.0))
                        .p(px(20.0))
                        .rounded_lg()
                        .bg(rgb(0x1e1e23))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(div().text_size(px(18.0)).child(tr!("Review Team Imports")))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!("Check the names, jersey numbers, staff and kit colours before adding or updating a team.")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .id("tir-list")
                                        .w(px(240.0))
                                        .flex_none()
                                        .h_full()
                                        .overflow_y_scroll()
                                        .p(px(4.0))
                                        .rounded(px(6.0))
                                        .bg(rgba(0xffffff08))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .children(list),
                                )
                                .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(detail)),
                        )
                        .child(div().text_size(px(12.0)).child(if cloud {
                            tr!("Destination: iCloud Teams library. Accepted changes will sync to your devices.")
                        } else {
                            tr!("Destination: local Teams library.")
                        }))
                        .when_some(sheet.error.clone(), |d, e| {
                            d.child(div().text_size(px(12.0)).text_color(rgb(0xef4444)).child(e))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(small_button("tir-refresh", tr!("Refresh"), true).on_click(cx.listener(|app, _, _, cx| {
                                    app.reload_team_import_review();
                                    cx.notify();
                                })))
                                .child(div().flex_1())
                                .child(
                                    small_button("tir-close", tr!("Close"), true)
                                        .on_click(cx.listener(|app, _, _, cx| app.close_team_import_review(cx))),
                                )
                                .child(
                                    small_button("tir-reject", tr!("Reject"), can_decide)
                                        .when(can_decide, |b| {
                                            b.text_color(rgb(ACCENT_RED))
                                                .on_click(cx.listener(|app, _, _, cx| app.decide_team_import(false, cx)))
                                        }),
                                )
                                .child(
                                    small_button("tir-accept", accept_label, can_decide)
                                        .when(can_decide, |b| {
                                            b.bg(rgb(ACCENT_BLUE))
                                                .text_color(rgb(0xffffff))
                                                .on_click(cx.listener(|app, _, _, cx| app.decide_team_import(true, cx)))
                                        }),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_team_import_detail(&self, proposal: &TeamReviewProposal) -> gpui::AnyElement {
        let team = &proposal.team;
        let existing = match proposal.kind {
            ProposalKind::Update => self.team_store.team(&team.id),
            ProposalKind::Create => None,
        };
        let kit = |label: &'static str, color: crate::teams::KitColor| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(kit_dot_badge(color, 16.0).w(px(16.0)))
                .child(div().text_size(px(11.0)).child(tr(label).to_string()))
        };
        let kits = div()
            .flex()
            .items_center()
            .gap_3()
            .when_some(team.emblem.as_ref(), |d, emblem| {
                d.child(
                    div()
                        .id("tir-emblem")
                        .tooltip(make_tooltip(tr!("Emblem: %@", tr(emblem.layout.display_name()))))
                        .child(team_emblem(emblem, 18.0)),
                )
            })
            .child(kit("Primary", team.primary_color))
            .when_some(team.secondary_color, |d, c| d.child(kit("Alternate", c)))
            .when_some(team.goalkeeper_color, |d, c| d.child(kit("Goalkeeper", c)));

        let section_title = |text: String| {
            div()
                .pt_2()
                .pb_1()
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_SECONDARY))
                .child(text)
        };
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        let shows_staff = proposal.kind == ProposalKind::Create || proposal.changes.staff;
        if shows_staff {
            rows.extend(staff_rows(existing, team, &section_title));
        }
        rows.push(section_title(tr!("Players").to_string()).into_any_element());
        for player in &team.members {
            let old = existing.and_then(|e| player.number_value().and_then(|n| e.player_for_number(n)));
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py(px(2.0))
                    .text_size(px(12.0))
                    .child(div().w(px(55.0)).flex_none().flex().justify_end().child(player.number.clone()))
                    .child(div().flex_1().min_w_0().child(player.name.clone()))
                    .when(existing.is_some(), |d| match old {
                        None => d.child(
                            div().text_size(px(10.0)).font_weight(gpui::FontWeight::MEDIUM).text_color(rgb(ACCENT_GREEN)).child(tr!("Added")),
                        ),
                        Some(o) if o.name != player.name => {
                            d.child(div().text_size(px(10.0)).text_color(rgb(ACCENT_ORANGE)).child(tr!("Was: %@", o.name)))
                        }
                        Some(_) => d,
                    })
                    .when(old.is_some_and(|o| o.known_person_id.is_some()), |d| {
                        d.child(
                            div()
                                .id(ElementId::Name(format!("tir-link-{}", player.id).into()))
                                .text_size(px(11.0))
                                .text_color(rgb(ACCENT_GREEN))
                                .tooltip(make_tooltip(tr!("Existing face link will be preserved")))
                                .child("◉"),
                        )
                    })
                    .into_any_element(),
            );
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child(sport_glyph(team.effective_sport())))
                    .child(div().text_size(px(14.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(team.name.clone()))
                    .children(team_category_badge(team.category))
                    .when(proposal.kind == ProposalKind::Update, |d| {
                        d.child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Update to existing team")))
                    }),
            )
            .child(kits)
            .when_some(existing.and_then(|e| update_summary(e, team, proposal.changes)), |d, summary| {
                d.child(div().text_size(px(11.0)).text_color(rgb(TEXT_SECONDARY)).child(summary))
            })
            .child(
                div()
                    .id("tir-detail-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_2()
                    .rounded(px(6.0))
                    .bg(rgba(0xffffff08))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .children(rows),
            )
            .into_any_element()
    }
}

/// "Name: A → B · +2 added · 1 updated · −1 removed · Coaches & staff: 2 → 3" (SwiftUI
/// `updateSummary`), or `None` when nothing listed changed.
fn update_summary(existing: &Team, proposed: &Team, changes: ReviewedChanges) -> Option<String> {
    let numbers = |t: &Team| -> HashSet<u32> { t.members.iter().filter_map(|m| m.number_value()).collect() };
    let (old, new) = (numbers(existing), numbers(proposed));
    let added = new.difference(&old).count();
    let removed = old.difference(&new).count();
    let renamed = proposed
        .members
        .iter()
        .filter(|p| {
            p.number_value()
                .and_then(|n| existing.player_for_number(n))
                .is_some_and(|o| o.name != p.name)
        })
        .count();
    let mut parts: Vec<String> = Vec::new();
    if existing.name != proposed.name {
        parts.push(tr!("Name: %@ → %@", existing.name, proposed.name));
    }
    if existing.effective_sport() != proposed.effective_sport() {
        parts.push(tr!(
            "Sport: %@ → %@",
            tr(existing.effective_sport().display_name()),
            tr(proposed.effective_sport().display_name())
        ));
    }
    // Only what approval applies: a category the request leaves alone stays as saved.
    if changes.category && existing.category != proposed.category {
        let name = |c: Option<crate::teams::TeamCategory>| c.map_or(tr!("Unspecified"), |c| c.display_name());
        parts.push(tr!("Category: %@ → %@", name(existing.category), name(proposed.category)));
    }
    if added > 0 {
        parts.push(tr!("+%lld added", added));
    }
    if renamed > 0 {
        parts.push(tr!("%lld updated", renamed));
    }
    if removed > 0 {
        parts.push(tr!("−%lld removed", removed));
    }
    if changes.staff {
        parts.push(tr!(
            "Coaches & staff: %lld → %lld",
            existing.effective_staff().len(),
            proposed.effective_staff().len()
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Staff in the proposal, plus anyone it would remove from the saved team (SwiftUI
/// `staffSection`).
fn staff_rows(existing: Option<&Team>, proposed: &Team, title: &dyn Fn(String) -> gpui::Div) -> Vec<gpui::AnyElement> {
    let current: Vec<&crate::teams::TeamStaffMember> = existing.map(|e| e.effective_staff()).unwrap_or_default();
    let staff = proposed.effective_staff();
    let removed: Vec<_> = current.iter().filter(|m| !staff.iter().any(|s| s.id == m.id)).collect();
    if staff.is_empty() && removed.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![title(tr!("Coaches & Staff").to_string()).into_any_element()];
    for member in &staff {
        let old = current.iter().find(|c| c.id == member.id);
        let note = if existing.is_some() && old.is_none() {
            Some((tr!("Added").to_string(), ACCENT_GREEN))
        } else if let Some(old) = old.filter(|o| o.display_role() != member.display_role()) {
            Some((tr!("Was: %@", old.display_role()), ACCENT_ORANGE))
        } else {
            old.filter(|o| o.trimmed_name() != member.trimmed_name())
                .map(|o| (tr!("Was: %@", o.trimmed_name()), ACCENT_ORANGE))
        };
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_2()
                .py(px(2.0))
                .text_size(px(12.0))
                .child(div().child(member.trimmed_name().to_string()))
                .child(div().text_color(rgb(TEXT_SECONDARY)).child(member.display_role().to_string()))
                .child(div().flex_1())
                .when_some(note, |d, (text, color)| d.child(div().text_size(px(10.0)).text_color(rgb(color)).child(text)))
                .into_any_element(),
        );
    }
    for member in removed {
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_2()
                .py(px(2.0))
                .text_size(px(12.0))
                .text_color(rgb(TEXT_SECONDARY))
                .child(div().line_through().child(member.trimmed_name().to_string()))
                .child(div().child(member.display_role().to_string()))
                .child(div().flex_1())
                .child(div().text_size(px(10.0)).font_weight(gpui::FontWeight::MEDIUM).text_color(rgb(0xef4444)).child(tr!("Removed")))
                .into_any_element(),
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::TeamMember;

    #[test]
    fn update_summary_lists_what_changes() {
        let mut existing = Team::new_blank("Brann");
        existing.members = vec![TeamMember::player("9", "Finne"), TeamMember::player("1", "Keeper")];
        let mut proposed = existing.clone();
        assert_eq!(update_summary(&existing, &proposed, ReviewedChanges::default()), None);
        proposed.name = "SK Brann".into();
        proposed.members = vec![TeamMember::player("9", "Bard Finne"), TeamMember::player("10", "New")];
        assert_eq!(
            update_summary(&existing, &proposed, ReviewedChanges { staff: true, ..Default::default() }).unwrap(),
            "Name: Brann → SK Brann · +1 added · 1 updated · −1 removed · Coaches & staff: 0 → 0"
        );
    }

    #[test]
    fn update_summary_lists_a_category_only_when_the_request_changes_it() {
        let mut existing = Team::new_blank("Brann");
        existing.category = Some(crate::teams::TeamCategory::Women);
        let mut proposed = existing.clone();
        proposed.category = None;
        assert_eq!(update_summary(&existing, &proposed, ReviewedChanges::default()), None);
        let changes = ReviewedChanges { category: true, ..Default::default() };
        assert!(update_summary(&existing, &proposed, changes).is_some());
    }
}
