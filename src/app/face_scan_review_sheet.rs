//! "Review Authorized Face Scan…" from the face bar's Scan menu (SwiftUI
//! `AutomationNativeFaceScanReviewView` and `MCPNativeFaceScanReviewModel` @ 76156ef1).
//!
//! Prepare captures the open folder's exact photo inventory, if the folder is inside an
//! MCP-authorized root ([`crate::face_scan_review`]). The user reviews the list and options and
//! gives explicit consent. Start then rechecks the folder, writes an admitted receipt, scans
//! exactly the reviewed photos (and reads jersey numbers when asked), and completes the receipt.
//! Closing the sheet doesn't stop a running scan; its receipt is still completed.

use super::*;
use crate::face_scan_review::{
    self as review_backend, Outcome, PrepareError, ReceiptStore, ReceiptSummary, Review, ScanEvidence,
};
use crate::mcp_authorization::AuthorizationError;

/// Face data saves during the running scan, for a reviewed scan's receipt.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct FaceScanTally {
    pub saved_documents: usize,
    pub save_failed: bool,
}

#[derive(Default)]
pub(crate) struct FaceScanReviewState {
    open: bool,
    folder: Option<PathBuf>,
    force_full_scan: bool,
    include_jersey_numbers: bool,
    preparing: bool,
    starting: bool,
    review: Option<Review>,
    acknowledges_scan: bool,
    acknowledges_reset: bool,
    running: Option<RunningReview>,
    message: Option<String>,
    receipt: Option<ReceiptSummary>,
    /// Bumped by dismissal so a stale preparation can't publish its review.
    generation: u64,
}

struct RunningReview {
    operation_id: uuid::Uuid,
    dir: PathBuf,
    photo_count: usize,
    include_jerseys: bool,
    faces_before: HashSet<uuid::Uuid>,
    cancel_requested: bool,
    /// The face part finished; the receipt waits for the jersey pass.
    after_faces: Option<ScanEvidence>,
}

impl PhotoApp {
    pub(crate) fn face_scan_review_open(&self) -> bool {
        self.face_scan_review.open
    }

    /// A reviewed scan is being admitted or runs (SwiftUI `isRunning`).
    pub(crate) fn face_scan_review_running(&self) -> bool {
        self.face_scan_review.running.is_some() || self.face_scan_review.starting
    }

    pub(crate) fn open_face_scan_review(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else { return };
        self.dismiss_face_scan_review();
        let state = &mut self.face_scan_review;
        state.open = true;
        state.folder = Some(dir);
        if state.running.is_none() {
            state.receipt = None;
        }
        cx.notify();
    }

    pub(crate) fn close_face_scan_review(&mut self, cx: &mut Context<Self>) {
        self.dismiss_face_scan_review();
        self.face_scan_review.open = false;
        cx.notify();
    }

    /// SwiftUI `dismiss()`: drops the review and its consent. A running scan keeps going.
    fn dismiss_face_scan_review(&mut self) {
        let state = &mut self.face_scan_review;
        state.generation = state.generation.wrapping_add(1);
        state.review = None;
        state.preparing = false;
        state.acknowledges_scan = false;
        state.acknowledges_reset = false;
        if state.running.is_none() && !state.starting {
            state.message = None;
        }
    }

    fn can_start_face_scan_review(&self) -> bool {
        let state = &self.face_scan_review;
        state.review.as_ref().is_some_and(|r| r.consent_complete(state.acknowledges_scan, state.acknowledges_reset))
            && !self.face_scan_review_running()
            && !state.preparing
    }

    fn prepare_face_scan_review(&mut self, cx: &mut Context<Self>) {
        if self.face_scan_review_running() || self.face_scan_review.preparing {
            self.face_scan_review.message =
                Some(tr!("Wait for the retained face scan to finish before preparing another review.").to_string());
            cx.notify();
            return;
        }
        let Some(folder) = self.face_scan_review.folder.clone() else { return };
        self.dismiss_face_scan_review();
        let state = &mut self.face_scan_review;
        state.receipt = None;
        state.preparing = true;
        let generation = state.generation;
        let (force, jerseys) = (state.force_full_scan, state.include_jersey_numbers);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { review_backend::prepare(&folder, force, jerseys) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let state = &mut app.face_scan_review;
                if state.generation != generation {
                    return;
                }
                state.preparing = false;
                match result {
                    Ok(prepared) => state.review = Some(Review::new(prepared)),
                    Err(e) => state.message = Some(prepare_error_text(&e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// SwiftUI `start()`: recheck the reviewed folder, admit a receipt, then scan exactly the
    /// reviewed photos. The consent is used once.
    fn start_face_scan_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_start_face_scan_review() {
            return;
        }
        let state = &mut self.face_scan_review;
        let Some(review) = state.review.take() else { return };
        state.acknowledges_scan = false;
        state.acknowledges_reset = false;
        if !review.is_fresh() {
            state.message = Some(tr!("This review expired. Prepare a new review.").to_string());
            cx.notify();
            return;
        }
        state.starting = true;
        state.message = Some(tr!("Admitting the reviewed face scan…").to_string());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let checked = review.clone();
            let result = cx
                .background_executor()
                .spawn(async move { review_backend::revalidate(&checked.prepared) })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.face_scan_review.starting = false;
                if let Err(message) = app.admit_face_scan_review(review, result, window, cx) {
                    app.face_scan_review.message =
                        Some(tr!("Face scan stopped or could not be admitted: %@. Inspect retained receipts before retrying.", message));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn admit_face_scan_review(
        &mut self,
        review: Review,
        recheck: Result<review_backend::PreparedFolder, PrepareError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        recheck.map_err(|e| prepare_error_text(&e))?;
        if !review.is_fresh() {
            return Err(tr!("This review expired. Prepare a new review.").to_string());
        }
        let dir = review.prepared.folder.clone();
        if self.current_dir.as_ref() != Some(&dir) {
            return Err(tr!("Open the reviewed folder to start its face scan.").to_string());
        }
        if self.any_face_scan_running() {
            return Err(tr!("A face scan is already running.").to_string());
        }
        if self.face_model_download.is_downloading() {
            return Err(tr!("Face model readiness changed. Prepare a new review after the model is available.").to_string());
        }
        let operation_id = uuid::Uuid::new_v4();
        let receipts = ReceiptStore::shared();
        receipts.admit(&review, operation_id).map_err(|e| receipt_error_text(e).to_string())?;
        receipts.mark_execution_possible(operation_id).map_err(|e| receipt_error_text(e).to_string())?;

        let prepared = &review.prepared;
        let mut entries: Vec<(PathBuf, String)> =
            prepared.images.iter().map(|i| (dir.join(&i.name), i.name.clone())).collect();
        if !prepared.force_full_scan {
            // An incremental scan only reads the reviewed photos that still need it.
            entries = self.face_db.photos_needing_scan(&entries, false);
        }
        self.face_scan_review.running = Some(RunningReview {
            operation_id,
            dir: dir.clone(),
            photo_count: prepared.images.len(),
            include_jerseys: prepared.include_jersey_numbers,
            faces_before: self.face_db.detections.iter().map(|d| d.id.0).collect(),
            cancel_requested: false,
            after_faces: None,
        });
        self.face_scan_review.message =
            Some(tr!("Face scan running. Cancellation preserves already committed effects.").to_string());
        if prepared.include_jersey_numbers {
            self.sports.ui.pending_after_faces = Some(dir.clone());
        }
        if entries.is_empty() {
            // Nothing new to scan for faces: go straight to the jersey pass, if asked.
            self.face_scan_tally = FaceScanTally::default();
            self.face_scan_finished_for_jerseys(&dir, false, window, cx);
            self.face_scan_finished_for_review(&dir, false, 0, 0, cx);
        } else {
            self.start_face_scan(dir, entries, window, cx);
        }
        Ok(())
    }

    /// The scan of `dir` ended. A reviewed scan completes its receipt now, or after the jersey
    /// pass it started.
    pub(crate) fn face_scan_finished_for_review(
        &mut self,
        dir: &Path,
        cancelled: bool,
        processed: usize,
        failed: usize,
        cx: &mut Context<Self>,
    ) {
        let displayed = self.current_dir.as_deref() == Some(dir);
        let current_ids: Vec<uuid::Uuid> = if displayed {
            self.face_db.detections.iter().map(|d| d.id.0).collect()
        } else {
            Vec::new()
        };
        let tally = self.face_scan_tally;
        let jersey_running = self.sports.jersey_pass.is_some();
        let Some(running) = self.face_scan_review.running.as_mut() else { return };
        if running.dir != dir || running.after_faces.is_some() {
            return;
        }
        let mut committed: Vec<uuid::Uuid> =
            current_ids.into_iter().filter(|id| !running.faces_before.contains(id)).collect();
        committed.sort();
        committed.dedup();
        let evidence = ScanEvidence {
            processed,
            failed,
            photo_count: running.photo_count,
            committed_face_ids: committed,
            committed_documents: tally.saved_documents,
            persistence_failed: tally.save_failed,
            cancelled: cancelled || running.cancel_requested,
        };
        if running.include_jerseys && !evidence.cancelled && jersey_running {
            running.after_faces = Some(evidence);
            return;
        }
        self.complete_face_scan_review(evidence, cx);
    }

    /// The jersey pass ended: a reviewed scan waiting for it completes its receipt.
    pub(crate) fn jersey_pass_finished_for_review(&mut self, cancelled: bool, save_failed: bool, cx: &mut Context<Self>) {
        let Some(running) = self.face_scan_review.running.as_mut() else { return };
        let Some(mut evidence) = running.after_faces.take() else { return };
        evidence.cancelled |= cancelled || running.cancel_requested;
        if save_failed {
            evidence.persistence_failed = true;
        } else {
            evidence.committed_documents += 1;
        }
        self.complete_face_scan_review(evidence, cx);
    }

    fn complete_face_scan_review(&mut self, evidence: ScanEvidence, cx: &mut Context<Self>) {
        let Some(running) = self.face_scan_review.running.take() else { return };
        match ReceiptStore::shared().complete(running.operation_id, &evidence) {
            Ok(summary) => {
                self.face_scan_review.message = Some(completion_message(summary.outcome).to_string());
                self.face_scan_review.receipt = Some(summary);
            }
            Err(e) => {
                self.face_scan_review.message = Some(tr!(
                    "The face scan has finished, but its receipt could not be loaded: %@. Inspect retained operation history before retrying.",
                    receipt_error_text(e)
                ));
            }
        }
        cx.notify();
    }

    fn cancel_face_scan_review(&mut self, cx: &mut Context<Self>) {
        let dir = match self.face_scan_review.running.as_mut() {
            Some(running) if !running.cancel_requested => {
                running.cancel_requested = true;
                running.dir.clone()
            }
            _ => return,
        };
        if self.sports.ui.pending_after_faces.as_deref() == Some(dir.as_path()) {
            self.sports.ui.pending_after_faces = None;
        }
        self.face_scan_cancel.store(true, Ordering::Relaxed);
        self.cancel_jersey_scan();
        self.face_scan_review.message =
            Some(tr!("Cancellation requested. Waiting for the retained scanner to finish.").to_string());
        cx.notify();
    }

    // ── Rendering ───────────────────────────────────────────────────────────────────────────

    pub(super) fn render_face_scan_review_sheet(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let state = &self.face_scan_review;
        if !state.open {
            return None;
        }
        let running = self.face_scan_review_running();
        let busy = running || state.preparing;
        let caption = |text: String| div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(text);
        let line = |text: String| div().text_sm().text_color(rgb(TEXT_PRIMARY)).child(text);

        let mut body = div().flex().flex_col().gap_2p5();
        body = body
            .child(caption(
                tr!("Prepare a local face scan for an authorized folder, then review its exact immediate photo inventory and saved-data effects. Preparing does not start a scan or download a model.").to_string(),
            ))
            .child(check_row("face-review-full", tr!("Full scan: reset saved face results"), state.force_full_scan, !busy).on_click(
                cx.listener(|app, _, _, cx| {
                    if app.face_scan_review_running() || app.face_scan_review.preparing {
                        return;
                    }
                    app.face_scan_review.force_full_scan = !app.face_scan_review.force_full_scan;
                    app.dismiss_face_scan_review();
                    cx.notify();
                }),
            ))
            .child(
                check_row(
                    "face-review-jersey",
                    tr!("Recognize jersey numbers (requires a full scan)"),
                    state.include_jersey_numbers,
                    !busy,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    if app.face_scan_review_running() || app.face_scan_review.preparing {
                        return;
                    }
                    app.face_scan_review.include_jersey_numbers = !app.face_scan_review.include_jersey_numbers;
                    app.dismiss_face_scan_review();
                    cx.notify();
                })),
            )
            .child(
                div().flex().child(
                    sheet_button("face-review-prepare", tr!("Prepare Current Folder Face Scan"), !busy, false)
                        .when(!busy, |b| b.on_click(cx.listener(|app, _, _, cx| app.prepare_face_scan_review(cx)))),
                ),
            );

        if let Some(review) = &state.review {
            let prepared = &review.prepared;
            let count = prepared.images.len();
            let expires = chrono::DateTime::<chrono::Local>::from(review.expires_at);
            let can_start = self.can_start_face_scan_review();
            body = body
                .child(line(prepared.folder.to_string_lossy().into_owned()))
                .child(line(tr!("Exact reviewed inventory: %lld photos", count)))
                .child(
                    div()
                        .id("face-review-inventory")
                        .max_h(px(160.0))
                        .overflow_y_scroll()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(0x1c1c21))
                        .flex()
                        .flex_col()
                        .children(prepared.images.iter().map(|i| {
                            div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(i.name.clone())
                        })),
                )
                .child(line(
                    if prepared.force_full_scan {
                        tr!("Full scan; saved face results will be reset.")
                    } else {
                        tr!("Incremental scan.")
                    }
                    .to_string(),
                ))
                .child(line(
                    if prepared.include_jersey_numbers {
                        tr!("Jersey number recognition included.")
                    } else {
                        tr!("Jersey number recognition excluded.")
                    }
                    .to_string(),
                ))
                .children(consequences(prepared.force_full_scan).into_iter().map(|t| caption(t.to_string())))
                .child(caption(tr!(
                    "Review expires at %@. Changed inventory, authorization, model readiness or dismissal requires a new review.",
                    crate::locale_format::format_time(expires, crate::locale_format::TimeStyle::Standard)
                )))
                .child(
                    check_row(
                        "face-review-consent",
                        tr!("I approve scanning exactly these photos and saving local face data"),
                        state.acknowledges_scan,
                        !running,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.face_scan_review.acknowledges_scan = !app.face_scan_review.acknowledges_scan;
                        cx.notify();
                    })),
                )
                .when(prepared.force_full_scan, |b| {
                    b.child(
                        check_row(
                            "face-review-reset-consent",
                            tr!("I approve resetting saved face results and deleting their thumbnails"),
                            state.acknowledges_reset,
                            !running,
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.face_scan_review.acknowledges_reset = !app.face_scan_review.acknowledges_reset;
                            cx.notify();
                        })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            sheet_button("face-review-start", tr!("Start Reviewed Face Scan"), can_start, true)
                                .when(can_start, |b| b.on_click(cx.listener(|app, _, window, cx| app.start_face_scan_review(window, cx)))),
                        )
                        .child(sheet_button("face-review-dismiss", tr!("Dismiss Review"), true, false).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.dismiss_face_scan_review();
                                cx.notify();
                            }),
                        )),
                );
        }

        if state.preparing {
            body = body.child(caption(tr!("Preparing exact inventory…").to_string()));
        }
        if let Some(running) = &state.running {
            if self.is_scanning_faces && self.face_scan_total > 0 {
                body = body.child(caption(tr!("Processed %lld of %lld photos", self.face_scan_done, self.face_scan_total)));
            }
            let can_cancel = !running.cancel_requested;
            body = body.child(
                div().flex().child(
                    sheet_button("face-review-cancel", tr!("Cancel Retained Face Scan"), can_cancel, false)
                        .when(can_cancel, |b| b.on_click(cx.listener(|app, _, _, cx| app.cancel_face_scan_review(cx)))),
                ),
            );
        }
        if let Some(message) = &state.message {
            body = body.child(line(message.clone()));
        }
        if let Some(receipt) = &state.receipt {
            body = body
                .child(caption(tr!("Receipt: %@", receipt.operation_id.as_hyphenated().to_string())))
                .child(caption(tr!(
                    "Processed %lld; failed %lld. Committed thumbnails %lld; documents %lld.",
                    receipt.processed,
                    receipt.failed,
                    receipt.committed_thumbnails,
                    receipt.committed_documents
                )));
        }

        Some(
            div()
                .id("face-review-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x09090b99))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("face-review-sheet")
                        .w(px(580.0))
                        .max_h(px(640.0))
                        .rounded_lg()
                        .bg(rgb(0x232329))
                        .border_1()
                        .border_color(rgb(0x3a3a44))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .p_4()
                                .flex()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(rgb(0x3a3a44))
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(tr!("Review Authorized Face Scan")),
                                )
                                .child(sheet_button("face-review-close", tr!("Close"), true, false).on_click(
                                    cx.listener(|app, _, _, cx| app.close_face_scan_review(cx)),
                                )),
                        )
                        .child(div().id("face-review-body").p_4().flex_1().overflow_y_scroll().child(body)),
                )
                .into_any_element(),
        )
    }
}

fn check_row(id: &'static str, label: &'static str, on: bool, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .when(enabled, |d| d.cursor_pointer())
        .when(!enabled, |d| d.opacity(0.5))
        .child(
            div()
                .size(px(14.0))
                .flex_shrink_0()
                .rounded(px(3.0))
                .border_1()
                .border_color(if on { rgb(ACCENT_BLUE) } else { rgb(0x52525b) })
                .bg(if on { rgb(ACCENT_BLUE) } else { rgb(0x1c1c21) })
                .flex()
                .items_center()
                .justify_center()
                .when(on, |d| d.child(icons::icon(icons::CHECK, 10.0, 0xffffff))),
        )
        .child(div().text_sm().text_color(rgb(TEXT_PRIMARY)).child(label))
}

fn sheet_button(id: &'static str, label: &'static str, enabled: bool, prominent: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .text_xs()
        .bg(if prominent && enabled { rgb(ACCENT_BLUE) } else { rgb(0x34343c) })
        .text_color(if enabled { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
        .when(enabled, |b| b.cursor_pointer().hover(|s| s.opacity(0.9)))
        .child(label)
}

/// SwiftUI `MCPNativeFaceScanReviewService.prepare` consequences.
fn consequences(force_full_scan: bool) -> Vec<&'static str> {
    let mut lines = vec![
        tr!("Scans every listed immediate photo locally for faces; optional jersey recognition uses the exact reviewed options."),
        tr!("Execution can create face thumbnails, embeddings and folder face data. Cancellation does not undo committed effects."),
    ];
    if force_full_scan {
        lines.push(tr!("A full scan resets existing folder face results and may delete their thumbnails before replacing results."));
    }
    lines
}

/// SwiftUI `completionMessage`.
fn completion_message(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Verified => tr!("Face scan completed. The retained receipt records committed effects."),
        Outcome::Cancelled => tr!("Face scan cancelled before committed effects."),
        Outcome::RecoveryRequired => {
            tr!("Face scan requires review. Preserve the receipt and inspect saved face data before another scan.")
        }
        Outcome::Failed => tr!("Face scan did not complete successfully. Inspect the retained receipt before another scan."),
    }
}

fn prepare_error_text(error: &PrepareError) -> String {
    match error {
        PrepareError::Authorization(e) => authorization_error_text(*e).to_string(),
        PrepareError::InvalidArguments => {
            tr!("Face scan preparation requires an absolute folder path and optional Boolean scan options.").to_string()
        }
        PrepareError::InvalidInventory => tr!(
            "Face scanning requires a nonempty complete immediate inventory of local regular supported images, without links or pending downloads."
        )
        .to_string(),
        PrepareError::StaleSnapshot => tr!("The folder image inventory changed. Prepare the face scan again.").to_string(),
        PrepareError::AuthorizationChanged => {
            tr!("Automation folder authorization changed. Prepare the face scan again.").to_string()
        }
    }
}

/// SwiftUI `MCPAuthorizationError` descriptions.
fn authorization_error_text(error: AuthorizationError) -> &'static str {
    match error {
        AuthorizationError::Disabled => tr!("Local automation is disabled in Photo Agent Settings."),
        AuthorizationError::InvalidConfiguration => tr!("The local automation authorization record is invalid."),
        AuthorizationError::RelativePath => tr!("Relative paths are not accepted."),
        AuthorizationError::Traversal => tr!("Parent-directory path traversal is not accepted."),
        AuthorizationError::Unavailable => tr!("The target is unavailable."),
        AuthorizationError::RootChanged => tr!("An authorized folder changed identity and must be authorized again."),
        AuthorizationError::OutsideAuthorizedRoots => tr!("The target is outside the explicitly authorized folders."),
        AuthorizationError::AliasOrSymbolicLink => {
            tr!("Aliases and symbolic links are not accepted as automation targets.")
        }
        AuthorizationError::SpecialFile => tr!("Only regular files and directories can be automation targets."),
        AuthorizationError::PrivateAppStorage => tr!("Photo Agent private storage cannot be used as an automation target."),
    }
}

fn receipt_error_text(error: review_backend::ReceiptError) -> &'static str {
    use review_backend::ReceiptError;
    match error {
        ReceiptError::Capacity => tr!("The retained face scan receipt archive is full."),
        ReceiptError::InvalidStorage => tr!("The retained face scan receipt archive cannot be verified."),
        ReceiptError::InvalidTransition => tr!("The retained face scan receipt cannot enter the requested state."),
        ReceiptError::StorageUnavailable => tr!("Private face scan receipt storage is unavailable."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_scans_warn_about_the_reset() {
        assert_eq!(consequences(false).len(), 2);
        assert_eq!(consequences(true).len(), 3);
    }
}
