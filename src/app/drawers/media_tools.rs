//! Modals & workflow controllers for:
//! - Local AI Description Assistant (`DescriptionAssistantView`) & VLM Auto Draft Advisor (`AutoDevelopVLMAdvisor`)
//! - Live FFmpeg Whisper + Silero VAD Batch Voice Memo Transcription UI
//! - Full-Screen Video Player (`FullScreenVideoPlayer`) & Video Still Extraction (`VideoStillExtractionView`)
//! - Web Import / Web Downloads (`WebImportView`)
//! - Jersey / Bib OCR & Clothing Feature Confirmation (`FaceJerseyScanConfirmation`)
//! - SAM2 AI Masking creation & interactive left/right-click point refinement

use super::*;
use crate::ai_assist::{
    DescriptionPromptContext, DescriptionStyle, encode_photo_for_vlm_jpeg, load_vlm_settings,
    request_vlm_auto_draft_advice, request_vlm_description_draft,
};
use crate::ai_masking::{
    AiMaskModelKind, AiMaskPoint, AiMaskPromptBox, AiMaskSelectionSize, AiMaskTarget,
    JerseyScanCandidate, clothing_cosine_similarity, detect_jersey_contrast_score,
    download_and_verify_ai_mask_model, extract_clothing_signature, generate_ai_mask_with_options,
    match_jersey_against_rosters, parse_jersey_digits, remove_ai_mask_model,
};
use crate::video_tools::{
    VideoStillFormat, extract_video_frame_bgra, format_timecode, probe_video_metadata,
    save_video_still,
};
use crate::voice_memo::{
    discover_folder_voice_memos, load_transcription_settings, load_verified_voice_memo,
    transcribe_voice_memo_with_ffmpeg,
};
use crate::web_import::{
    discover_web_import_candidates, download_web_image, load_web_import_history,
    save_web_import_history,
};
use image::RgbImage;

impl PhotoApp {
    /// Launch the dedicated Known People Library window (`ExpandedKnownPeopleView`).
    pub(crate) fn open_known_people_window(&mut self, cx: &mut Context<Self>) {
        let app_entity = cx.entity();
        let bounds = Bounds::centered(None, size(px(860.0), px(640.0)), cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Known People Library".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(12.0), px(18.0))),
            }),
            ..Default::default()
        };
        let _ = cx.open_window(opts, move |window, cx| {
            cx.new(|cx| {
                crate::app::known_people_window::ExpandedKnownPeopleWindow::new(
                    app_entity.clone(),
                    window,
                    cx,
                )
            })
        });
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 1. On-Demand AI Mask Models & Photo-Editor AI Masking
    // ─────────────────────────────────────────────────────────────────────────

    /// Queue optional AI mask model downloads (`None` = every missing model). Downloads run one
    /// at a time on a background worker that streams byte progress into the floating Develop
    /// canvas banner (PR #167); requests made while a download runs join the same batch.
    pub(crate) fn download_ai_mask_models(
        &mut self,
        which: Option<AiMaskModelKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kinds: Vec<AiMaskModelKind> = match which {
            Some(k) => vec![k],
            None => AiMaskModelKind::ALL
                .into_iter()
                .filter(|&k| !crate::ai_masking::is_ai_mask_model_installed(k))
                .collect(),
        };
        if kinds.is_empty() {
            self.ai_mask_model_download_status =
                Some("All AI masking models are already installed.".to_string());
            cx.notify();
            return;
        }
        let mut queued_any = false;
        for kind in kinds {
            queued_any |= self.ai_mask_downloads.enqueue(kind);
        }
        if !queued_any {
            cx.notify();
            return;
        }
        if self.is_downloading_ai_mask_models {
            // The running worker drains the queue; just refresh the status line.
            self.update_ai_mask_download_status_line();
            cx.notify();
            return;
        }

        self.is_downloading_ai_mask_models = true;
        self.ai_mask_model_download_cancel
            .store(false, Ordering::Relaxed);
        self.update_ai_mask_download_status_line();
        let label = self
            .ai_mask_model_download_status
            .clone()
            .unwrap_or_default();
        self.activity_text = label.clone();
        self.status_message = label.clone();
        self.log_activity(label, false);
        cx.notify();

        let cancel = Arc::clone(&self.ai_mask_model_download_cancel);
        cx.spawn_in(window, async move |this, cx| {
            let mut installed_names: Vec<&'static str> = Vec::new();
            let mut errors: Vec<String> = Vec::new();
            loop {
                let next = this
                    .update_in(cx, |app, _, cx| {
                        let next = app.ai_mask_downloads.start_next();
                        if next.is_some() {
                            app.update_ai_mask_download_status_line();
                            cx.notify();
                        }
                        next
                    })
                    .ok()
                    .flatten();
                let Some(kind) = next else { break };

                cancel.store(false, Ordering::Relaxed);
                let progress = Arc::new(crate::ai_masking::AiMaskDownloadProgress::default());
                let outcome: Arc<Mutex<Option<Result<(), String>>>> = Arc::new(Mutex::new(None));
                {
                    let cancel_bg = Arc::clone(&cancel);
                    let progress_bg = Arc::clone(&progress);
                    let outcome_bg = Arc::clone(&outcome);
                    cx.background_executor()
                        .spawn(async move {
                            let res = download_and_verify_ai_mask_model(
                                kind,
                                &cancel_bg,
                                Some(&progress_bg),
                            )
                            .map(|_| ())
                            .map_err(|e| e.to_string());
                            if let Ok(mut slot) = outcome_bg.lock() {
                                *slot = Some(res);
                            }
                        })
                        .detach();
                }

                let result = loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(200))
                        .await;
                    let finished = outcome.lock().ok().and_then(|mut slot| slot.take());
                    if let Some(res) = finished {
                        break res;
                    }
                    let fraction = progress.fraction(kind);
                    let verifying = progress.is_verifying();
                    let alive = this.update_in(cx, |app, _, cx| {
                        app.ai_mask_downloads.set_progress(kind, fraction, verifying);
                        cx.notify();
                    });
                    if alive.is_err() {
                        cancel.store(true, Ordering::Relaxed);
                    }
                };

                let was_cancelled = cancel.load(Ordering::Relaxed);
                let spec = kind.spec();
                let ready_generation = this
                    .update_in(cx, |app, _, cx| {
                        let generation = match &result {
                            Ok(()) => {
                                installed_names.push(spec.model_title);
                                app.ai_mask_downloads.finish(kind, Ok(()))
                            }
                            Err(_) if was_cancelled => app.ai_mask_downloads.finish_cancelled(kind),
                            Err(err) => {
                                errors.push(format!("{}: {err}", spec.model_title));
                                app.ai_mask_downloads.finish(kind, Err(err.clone()))
                            }
                        };
                        app.update_ai_mask_download_status_line();
                        cx.notify();
                        generation
                    })
                    .ok()
                    .flatten();
                if let Some(generation) = ready_generation {
                    let _ = this.update_in(cx, |app, _, cx| {
                        app.schedule_ai_mask_ready_banner_dismiss(generation, cx);
                    });
                }
            }

            let _ = this.update_in(cx, |app, _, cx| {
                app.is_downloading_ai_mask_models = false;
                app.activity_text = "Idle".to_string();
                if let Some(err) = errors.first() {
                    app.ai_mask_model_download_status = Some(format!("Stopped: {err}"));
                    app.status_message = format!("AI mask model download: {err}");
                    app.log_activity(app.status_message.clone(), true);
                } else if installed_names.is_empty() {
                    app.ai_mask_model_download_status = Some("Download cancelled".to_string());
                    app.status_message = "AI mask model download cancelled".to_string();
                } else {
                    let msg = format!(
                        "Installed & SHA-256 verified: {}",
                        installed_names.join(", ")
                    );
                    app.ai_mask_model_download_status = Some(msg.clone());
                    app.status_message = msg.clone();
                    app.log_activity(msg, false);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Settings-pane status line describing the active AI mask model download.
    fn update_ai_mask_download_status_line(&mut self) {
        if let Some(kind) = self.ai_mask_downloads.active() {
            let spec = kind.spec();
            self.ai_mask_model_download_status = Some(format!(
                "Downloading & verifying {} ({}, ~{} MB)...",
                spec.model_title,
                spec.license_name,
                spec.approx_mb()
            ));
        }
    }

    fn schedule_ai_mask_ready_banner_dismiss(&self, generation: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(
                    crate::ai_mask_downloads::AI_MASK_READY_BANNER_SECONDS,
                ))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.ai_mask_downloads.auto_dismiss(generation) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Cancel every queued or running AI mask model download (Settings "Cancel").
    pub(crate) fn cancel_ai_mask_model_download(&mut self, cx: &mut Context<Self>) {
        let outcome = self.ai_mask_downloads.cancel_all();
        if outcome.cancel_active || self.is_downloading_ai_mask_models {
            self.ai_mask_model_download_cancel
                .store(true, Ordering::Relaxed);
        }
        self.ai_mask_model_download_status = Some("Cancelling AI mask model download...".to_string());
        cx.notify();
    }

    /// Cancel the downloads shown in the floating Develop canvas banner.
    pub(crate) fn cancel_ai_mask_banner_downloads(
        &mut self,
        kinds: &[AiMaskModelKind],
        cx: &mut Context<Self>,
    ) {
        let outcome = self.ai_mask_downloads.cancel(kinds);
        if outcome.cancel_active {
            self.ai_mask_model_download_cancel
                .store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// "Try Again" on a failed download banner.
    pub(crate) fn retry_ai_mask_banner_downloads(
        &mut self,
        kinds: &[AiMaskModelKind],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for kind in self.ai_mask_downloads.retry_kinds(kinds) {
            self.download_ai_mask_models(Some(kind), window, cx);
        }
    }

    pub(crate) fn dismiss_ai_mask_download_banner(&mut self, cx: &mut Context<Self>) {
        self.ai_mask_downloads.dismiss();
        cx.notify();
    }

    pub(crate) fn remove_ai_mask_model_ui(
        &mut self,
        which: Option<AiMaskModelKind>,
        cx: &mut Context<Self>,
    ) {
        if self.is_downloading_ai_mask_models {
            return;
        }
        let kinds: Vec<AiMaskModelKind> = match which {
            Some(k) => vec![k],
            None => AiMaskModelKind::ALL.to_vec(),
        };
        let mut removed = Vec::new();
        for k in kinds {
            if let Err(err) = remove_ai_mask_model(k) {
                let msg = format!("Failed to remove {}: {err}", k.spec().model_title);
                self.ai_mask_model_download_status = Some(msg.clone());
                self.status_message = msg;
                cx.notify();
                return;
            }
            removed.push(k.spec().model_title);
        }
        let msg = if which.is_none() {
            "Removed all optional AI mask models".to_string()
        } else {
            format!("Removed {}", removed.join(", "))
        };
        self.ai_mask_model_download_status = Some(msg.clone());
        self.status_message = msg;
        cx.notify();
    }

    fn current_working_rgb_for_ai(&self) -> Option<RgbImage> {
        let base_lin = self.working.as_ref().map(|w| &w.linear)?;
        let turns = self.current_edits().rotation_quarter_turns % 4;
        let rotated;
        let lin = if turns != 0 {
            rotated = base_lin.rotated_quarter_turns(turns);
            &rotated
        } else {
            base_lin
        };
        let w = lin.width;
        let h = lin.height;
        if w == 0 || h == 0 {
            return None;
        }
        let mut raw = Vec::with_capacity((w * h * 3) as usize);
        for px in lin.pixels.chunks_exact(3) {
            let to_u8 = |v: f32| {
                let c = v.clamp(0.0, 1.0);
                let s = if c <= 0.0031308 {
                    12.92 * c
                } else {
                    1.055 * c.powf(1.0 / 2.4) - 0.055
                };
                (s.clamp(0.0, 1.0) * 255.0).round() as u8
            };
            raw.push(to_u8(px[0]));
            raw.push(to_u8(px[1]));
            raw.push(to_u8(px[2]));
        }
        RgbImage::from_raw(w, h, raw)
    }

    /// Map a viewport crop-relative point `(vx, vy)` into full rotated image coordinates `(0..=1)`.
    pub(crate) fn ai_viewport_point_to_full(&self, vx: f32, vy: f32) -> (f32, f32) {
        let c = self.current_edits().crop.sanitized();
        (
            (c.x + vx.clamp(0.0, 1.0) * c.w).clamp(0.0, 1.0),
            (c.y + vy.clamp(0.0, 1.0) * c.h).clamp(0.0, 1.0),
        )
    }

    fn current_face_boxes_for_ai(&self) -> Vec<crate::faces::FaceBox> {
        self.editing_path
            .as_ref()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()))
            .map(|fname| {
                self.face_db
                    .detections
                    .iter()
                    .filter(|d| d.photo_name == fname)
                    .map(|d| d.bbox)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn is_default_ai_layer_name(name: &str) -> bool {
        matches!(
            name,
            "Subject Mask"
                | "Background Mask"
                | "Sky Mask"
                | "Object Mask"
                | "Person Mask"
                | "AI Subject"
                | "AI Background"
                | "AI Sky"
                | "AI Object"
                | "AI Person"
                | "AI Point Prompt"
        )
    }

    /// Spawn off-thread AI mask generation for `layer_id` so heavy ONNX models (BiRefNet,
    /// SkySeg, SAM 2.1 Large) never block the GPUI event loop.
    pub(crate) fn regenerate_ai_mask_layer(
        &mut self,
        layer_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editing_path) = self.editing_path.clone() else {
            return;
        };
        let Some(rgb) = self.current_working_rgb_for_ai() else {
            return;
        };
        let Some((target, points, prompt_box, selection_size)) = self
            .current_edits()
            .layers
            .iter()
            .find(|l| l.id == layer_id && l.kind == MaskKind::AiMask)
            .map(|l| {
                (
                    l.ai_target.unwrap_or(AiMaskTarget::Object),
                    l.ai_points.clone(),
                    l.ai_box,
                    l.ai_selection_size,
                )
            })
        else {
            return;
        };

        let face_boxes = self.current_face_boxes_for_ai();
        self.ai_mask_request_seq = self.ai_mask_request_seq.wrapping_add(1);
        let req_seq = self.ai_mask_request_seq;
        self.ai_mask_busy = true;
        self.status_message = format!("Generating {}…", target.default_layer_name());
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let output = cx
                .background_executor()
                .spawn(async move {
                    generate_ai_mask_with_options(
                        &rgb,
                        target,
                        &points,
                        prompt_box,
                        selection_size,
                        &face_boxes,
                    )
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                // Ignore stale results if another request started or the user switched photos
                if app.ai_mask_request_seq != req_seq
                    || app.editing_path.as_ref() != Some(&editing_path)
                {
                    return;
                }
                app.ai_mask_busy = false;
                app.update_current_edits(
                    |s| {
                        if let Some(layer) = s
                            .layers
                            .iter_mut()
                            .find(|l| l.id == layer_id && l.kind == MaskKind::AiMask)
                        {
                            layer.ai_mask = Some(output.alpha.clone());
                        }
                    },
                    true,
                    window,
                    cx,
                );
                app.status_message = if output.no_sky_detected {
                    format!("No sky was detected in this image ({})", output.backend_label)
                } else if target.is_one_click() {
                    format!(
                        "{} ready ({}) — refine with levels, blur, or Brush",
                        target.default_layer_name(),
                        output.backend_label
                    )
                } else {
                    format!(
                        "{} updated ({}) — Click (+) or Drag Box · Right-click (−)",
                        target.default_layer_name(),
                        output.backend_label
                    )
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn add_ai_mask_layer(
        &mut self,
        target: AiMaskTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.working.is_none() {
            self.status_message = "Open a photo in Develop before creating an AI Mask".to_string();
            cx.notify();
            return;
        }
        let mut created_id = 0u64;
        self.update_current_edits(
            |s| {
                if s.layers.len() >= crate::edits::MAX_MASK_LAYERS {
                    return;
                }
                let next_id = s.layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
                let mut layer = MaskLayer::new(
                    next_id,
                    MaskKind::AiMask,
                    target.default_layer_name().to_string(),
                );
                layer.ai_target = Some(target);
                created_id = next_id;
                s.layers.push(layer);
            },
            true,
            window,
            cx,
        );
        if created_id > 0 {
            self.selected_layer_id = Some(created_id);
            self.brush_painting = false;
            self.ai_mask_point_subtract_mode = false;
            self.show_mask_overlay = true;
            if target.is_one_click() || target == AiMaskTarget::Person {
                self.regenerate_ai_mask_layer(created_id, window, cx);
            } else {
                self.status_message = format!(
                    "Created {} — Click an object or drag a box around it (Right-click subtracts)",
                    target.default_layer_name()
                );
                cx.notify();
            }
        }
    }

    pub(crate) fn switch_ai_mask_target(
        &mut self,
        layer_id: u64,
        target: AiMaskTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let should_generate = target.is_one_click() || target == AiMaskTarget::Person;
        self.update_current_edits(
            |s| {
                if let Some(layer) = s
                    .layers
                    .iter_mut()
                    .find(|l| l.id == layer_id && l.kind == MaskKind::AiMask)
                {
                    if Self::is_default_ai_layer_name(&layer.name) {
                        layer.name = target.default_layer_name().to_string();
                    }
                    layer.ai_target = Some(target);
                    if target.is_one_click() {
                        layer.ai_points.clear();
                        layer.ai_box = None;
                    }
                }
            },
            true,
            window,
            cx,
        );
        self.brush_painting = false;
        self.show_mask_overlay = true;
        if should_generate {
            self.regenerate_ai_mask_layer(layer_id, window, cx);
        } else {
            // If the layer already has prompts/box, re-evaluate immediately; otherwise invite click/drag
            let has_recipe = self
                .current_edits()
                .layers
                .iter()
                .find(|l| l.id == layer_id)
                .is_some_and(|l| l.ai_box.is_some() || !l.ai_points.is_empty());
            if has_recipe {
                self.regenerate_ai_mask_layer(layer_id, window, cx);
            } else {
                self.status_message =
                    "Object mode — Click an object or drag a box around it (Right-click subtracts)"
                        .to_string();
                cx.notify();
            }
        }
    }

    pub(crate) fn set_ai_mask_selection_size(
        &mut self,
        layer_id: u64,
        size: AiMaskSelectionSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_current_edits(
            |s| {
                if let Some(layer) = s
                    .layers
                    .iter_mut()
                    .find(|l| l.id == layer_id && l.kind == MaskKind::AiMask)
                {
                    layer.ai_selection_size = size;
                }
            },
            true,
            window,
            cx,
        );
        let has_recipe = self
            .current_edits()
            .layers
            .iter()
            .find(|l| l.id == layer_id)
            .is_some_and(|l| {
                l.ai_box.is_some()
                    || !l.ai_points.is_empty()
                    || l.ai_target == Some(AiMaskTarget::Person)
            });
        if has_recipe {
            self.regenerate_ai_mask_layer(layer_id, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn begin_ai_box_or_click_drag(&mut self, mx: f32, my: f32) {
        if let Some(pt) = self.map_edit_viewport_point(mx, my) {
            self.ai_box_drag_start = Some(pt);
            self.ai_box_drag_start_px = Some((mx, my));
            self.ai_box_drag_curr = None;
        }
    }

    pub(crate) fn finish_ai_box_or_click_drag(
        &mut self,
        mx: f32,
        my: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(start_norm) = self.ai_box_drag_start.take() else {
            return;
        };
        let start_px = self.ai_box_drag_start_px.take().unwrap_or((mx, my));
        let curr_norm = self
            .ai_box_drag_curr
            .take()
            .or_else(|| self.map_edit_viewport_point(mx, my))
            .unwrap_or(start_norm);
        let drag_dist = (mx - start_px.0).hypot(my - start_px.1);
        let full_start = self.ai_viewport_point_to_full(start_norm.0, start_norm.1);
        let full_curr = self.ai_viewport_point_to_full(curr_norm.0, curr_norm.1);

        if drag_dist >= 6.0
            && let Some(prompt_box) = AiMaskPromptBox::from_corners(full_start, full_curr)
        {
            self.set_ai_mask_prompt_box(prompt_box, window, cx);
        } else {
            let positive = !self.ai_mask_point_subtract_mode;
            self.add_ai_mask_point_prompt(full_start.0, full_start.1, positive, window, cx);
        }
    }

    pub(crate) fn set_ai_mask_prompt_box(
        &mut self,
        prompt_box: AiMaskPromptBox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        self.update_current_edits(
            |s| {
                if let Some(layer) = s
                    .layers
                    .iter_mut()
                    .find(|l| l.id == lid && l.kind == MaskKind::AiMask)
                {
                    if layer.ai_target.is_none_or(|t| t.is_one_click()) {
                        layer.ai_target = Some(AiMaskTarget::Object);
                        if Self::is_default_ai_layer_name(&layer.name) {
                            layer.name = AiMaskTarget::Object.default_layer_name().to_string();
                        }
                    }
                    layer.ai_box = Some(prompt_box);
                    layer.ai_points.clear();
                }
            },
            true,
            window,
            cx,
        );
        self.show_mask_overlay = true;
        self.regenerate_ai_mask_layer(lid, window, cx);
    }

    pub(crate) fn add_ai_mask_point_prompt(
        &mut self,
        nx: f32,
        ny: f32,
        positive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        let pt = AiMaskPoint {
            x: nx.clamp(0.0, 1.0),
            y: ny.clamp(0.0, 1.0),
            positive,
        };
        self.update_current_edits(
            |s| {
                if let Some(layer) = s
                    .layers
                    .iter_mut()
                    .find(|l| l.id == lid && l.kind == MaskKind::AiMask)
                {
                    if layer.ai_target.is_none_or(|t| t.is_one_click()) {
                        layer.ai_target = Some(AiMaskTarget::Object);
                        if Self::is_default_ai_layer_name(&layer.name) {
                            layer.name = AiMaskTarget::Object.default_layer_name().to_string();
                        }
                    }
                    if layer.ai_points.len() < AiMaskPoint::MAXIMUM_COUNT {
                        layer.ai_points.push(pt);
                    }
                }
            },
            true,
            window,
            cx,
        );
        self.show_mask_overlay = true;
        self.regenerate_ai_mask_layer(lid, window, cx);
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 2. VLM Auto Draft Advisor (`AutoDevelopVLMAdvisor`)
    // ─────────────────────────────────────────────────────────────────────────

    pub(crate) fn run_vlm_auto_draft_advisor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.editing_path.clone() else {
            self.status_message = "Open a photo in Develop to run VLM Auto Draft Advisor".to_string();
            cx.notify();
            return;
        };
        if self.vlm_advisor_busy {
            return;
        }
        let settings = load_vlm_settings();
        if !settings.enabled {
            self.status_message = "Enable VLM in Settings → Transcription & AI first".to_string();
            cx.notify();
            return;
        }
        let hint = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("photo")
            .to_string();
        self.vlm_advisor_busy = true;
        self.status_message = format!("Asking VLM ({}) for Develop advice…", settings.model_name);
        cx.notify();

        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let jpeg = encode_photo_for_vlm_jpeg(&path, 768)?;
                    request_vlm_auto_draft_advice(&settings, &jpeg, &hint)
                })
                .await;
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.vlm_advisor_busy = false;
                    match res {
                        Ok(advice) => {
                            let rationale = advice.rationale.clone();
                            app.vlm_last_advice = Some(advice.clone());
                            app.update_current_edits(
                                |ed| advice.apply_to_edit_settings(ed),
                                true,
                                window,
                                cx,
                            );
                            app.status_message = format!(
                                "VLM Advisor applied ({:+.2} EV): {}",
                                advice.exposure_delta,
                                if rationale.is_empty() {
                                    "Balanced tone & WB"
                                } else {
                                    &rationale
                                }
                            );
                        }
                        Err(e) => {
                            app.status_message = format!("VLM Advisor error: {e}");
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 3. Local AI Description Assistant (`DescriptionAssistantView`)
    // ─────────────────────────────────────────────────────────────────────────

    pub(crate) fn open_description_assistant(&mut self, cx: &mut Context<Self>) {
        self.show_description_assistant_modal = true;
        self.desc_assist_error = None;
        self.desc_assist_style = load_vlm_settings().description_style;
        cx.notify();
    }

    fn trigger_description_draft_generation(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.primary_index else {
            return;
        };
        let Some(entry) = self.photos.get(idx).cloned() else {
            return;
        };
        if self.desc_assist_busy {
            return;
        }
        let settings = load_vlm_settings();
        let meta = self.metadata_map.get(&entry.path).cloned().unwrap_or_default();
        let voice_transcript = load_verified_voice_memo(&entry.path)
            .ok()
            .flatten()
            .and_then(|(rec, _)| rec.transcript);
        let ctx_prompt = DescriptionPromptContext {
            file_name: entry.file_name.clone(),
            city: meta.location_created.city.clone(),
            country: meta.location_created.country.clone(),
            sublocation: meta.location_created.sublocation.clone(),
            event: meta.event.clone(),
            persons_shown: meta.person_shown.clone(),
            existing_headline: meta.headline.clone(),
            existing_description: meta.description.clone(),
            voice_memo_transcript: voice_transcript,
            custom_instruction: self.desc_assist_prompt_buf.value.clone(),
            style: self.desc_assist_style,
        };
        let path = entry.path.clone();
        self.desc_assist_busy = true;
        self.desc_assist_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let jpeg = encode_photo_for_vlm_jpeg(&path, 768)?;
                    request_vlm_description_draft(&settings, &jpeg, &ctx_prompt)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.desc_assist_busy = false;
                match res {
                    Ok(draft) => {
                        app.desc_assist_result = Some(draft);
                        app.desc_assist_error = None;
                    }
                    Err(e) => {
                        app.desc_assist_error = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn render_description_assistant_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.show_description_assistant_modal {
            return None;
        }
        let active_name = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|p| p.file_name.clone())
            .unwrap_or_else(|| "No photo selected".to_string());
        let focused = self.active_input == Some(InputFieldId::DescAssistPrompt);
        let draft = self.desc_assist_result.clone();
        let busy = self.desc_assist_busy;

        Some(
            div()
                .id("desc-assist-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000099))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_description_assistant_modal = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("desc-assist-dialog")
                        .w(px(620.0))
                        .max_h(px(680.0))
                        .p_5()
                        .rounded_lg()
                        .bg(rgb(0x1b1b20))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(icons::icon(icons::EDIT_SPARK, 15.0, ACCENT_BLUE))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!("AI Description Assistant — {active_name}")),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("btn-desc-assist-close")
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.show_description_assistant_modal = false;
                                            cx.notify();
                                        }))
                                        .child("Close"),
                                ),
                        )
                        // Style pills
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1p5()
                                .children(DescriptionStyle::ALL.into_iter().map(|st| {
                                    let active = self.desc_assist_style == st;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "da-style-{st:?}"
                                        ))))
                                        .px_2p5()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.desc_assist_style = st;
                                            cx.notify();
                                        }))
                                        .child(st.label())
                                })),
                        )
                        // Custom instruction input
                        .child(
                            div()
                                .id("da-custom-prompt-input")
                                .w_full()
                                .h(px(30.0))
                                .px_2p5()
                                .rounded_sm()
                                .bg(rgb(0x141418))
                                .border_1()
                                .border_color(if focused {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .flex()
                                .items_center()
                                .text_xs()
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|app, _, _, cx| {
                                        app.active_input = Some(InputFieldId::DescAssistPrompt);
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    if self.desc_assist_prompt_buf.value.is_empty() && !focused {
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("Optional extra prompt (e.g. 'Focus on the celebration, Norwegian style')")
                                            .into_any_element()
                                    } else {
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(self.desc_assist_prompt_buf.display_with_caret(focused))
                                            .into_any_element()
                                    },
                                ),
                        )
                        // Generate button
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Grounds output strictly in verified Persons Shown, Location, Event & Voice Memo."),
                                )
                                .child(
                                    div()
                                        .id("btn-da-generate")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_sm()
                                        .bg(if busy { rgb(0x2d3a50) } else { rgb(ACCENT_BLUE) })
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.trigger_description_draft_generation(cx);
                                        }))
                                        .child(if busy { "Generating…" } else { "Generate Draft" }),
                                ),
                        )
                        .when_some(self.desc_assist_error.clone(), |col, err| {
                            col.child(
                                div()
                                    .p_2p5()
                                    .rounded_sm()
                                    .bg(rgb(0x3a1c22))
                                    .border_1()
                                    .border_color(rgb(0xe5484d))
                                    .text_xs()
                                    .text_color(rgb(0xfca5a5))
                                    .child(err),
                            )
                        })
                        .when_some(draft, |col, res| {
                            let apply_res = res.clone();
                            col.child(
                                div()
                                    .p_3()
                                    .rounded_md()
                                    .bg(rgb(0x14161c))
                                    .border_1()
                                    .border_color(rgb(0x2a3448))
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x93c5fd))
                                            .child(format!("Headline: {}", res.headline)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(res.description.clone()),
                                    )
                                    .when(!res.keywords.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(rgb(0x86efac))
                                                .child(format!(
                                                    "Keywords: {}",
                                                    res.keywords.join(", ")
                                                )),
                                        )
                                    })
                                    .when(!res.alt_text.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(format!("Alt Text: {}", res.alt_text)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .pt_1()
                                            .flex()
                                            .justify_end()
                                            .child(
                                                div()
                                                    .id("btn-da-apply")
                                                    .px_3()
                                                    .py_1p5()
                                                    .rounded_sm()
                                                    .bg(rgb(ACCENT_GREEN))
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0x052e16))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if let Some(idx) = app.primary_index
                                                            && let Some(e) = app.photos.get(idx)
                                                        {
                                                            let p = e.path.clone();
                                                            let m = app.metadata_map.entry(p.clone()).or_default();
                                                            if !apply_res.headline.is_empty() {
                                                                m.headline = apply_res.headline.clone();
                                                            }
                                                            if !apply_res.description.is_empty() {
                                                                m.description = apply_res.description.clone();
                                                            }
                                                            if !apply_res.alt_text.is_empty() {
                                                                m.extended_description = apply_res.alt_text.clone();
                                                            }
                                                            for kw in &apply_res.keywords {
                                                                if !m.keywords.iter().any(|k| k.eq_ignore_ascii_case(kw)) {
                                                                    m.keywords.push(kw.clone());
                                                                }
                                                            }
                                                            let updated = m.clone();
                                                            let ed = app.edits.get(&p).cloned();
                                                            app.enqueue_metadata_write(p, updated, ed);
                                                            app.sync_form_from_selection();
                                                            app.show_description_assistant_modal = false;
                                                            app.status_message = "Applied AI Description draft to active photo".to_string();
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("Apply to Active Photo"),
                                            ),
                                    ),
                            )
                        }),
                ),
        )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 4. Live FFmpeg Whisper + Silero VAD Batch Voice Transcription Modal
    // ─────────────────────────────────────────────────────────────────────────

    pub(crate) fn open_voice_transcription_modal(&mut self, cx: &mut Context<Self>) {
        if let Some(ref dir) = self.current_dir {
            self.voice_batch_items = discover_folder_voice_memos(dir);
        } else {
            self.voice_batch_items.clear();
        }
        self.show_voice_transcription_modal = true;
        cx.notify();
    }

    pub(crate) fn transcribe_single_voice_memo(
        &mut self,
        photo_path: PathBuf,
        wav_path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let settings = load_transcription_settings();
        self.status_message = format!(
            "Transcribing {} via FFmpeg Whisper…",
            wav_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("memo.wav")
        );
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p_bg = photo_path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { transcribe_voice_memo_with_ffmpeg(&settings, &p_bg, &wav_path) })
                .await;
            let _ = this.update(cx, |app, cx| {
                match res {
                    Ok(rec) => {
                        let snippet = rec.transcript.clone().unwrap_or_default();
                        app.status_message = format!("Transcribed: {snippet}");
                        if let Some(ref dir) = app.current_dir {
                            app.voice_batch_items = discover_folder_voice_memos(dir);
                        }
                    }
                    Err(e) => {
                        app.status_message = format!("Transcription failed: {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_batch_voice_transcription(&mut self, cx: &mut Context<Self>) {
        if self.voice_batch_running || self.voice_batch_items.is_empty() {
            return;
        }
        let items: Vec<(PathBuf, PathBuf)> = self
            .voice_batch_items
            .iter()
            .filter(|e| e.existing_transcript.is_none())
            .map(|e| (e.photo_path.clone(), e.wav_path.clone()))
            .collect();
        if items.is_empty() {
            self.status_message = "All discovered voice memos already have transcripts".to_string();
            cx.notify();
            return;
        }
        let settings = load_transcription_settings();
        let cancel = Arc::new(AtomicBool::new(false));
        self.voice_batch_cancel = cancel.clone();
        self.voice_batch_running = true;
        self.voice_batch_done = 0;
        self.voice_batch_total = items.len();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let mut ok_count = 0usize;
            let mut last_err: Option<String> = None;
            for (photo, wav) in items {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let s_clone = settings.clone();
                let r = cx
                    .background_executor()
                    .spawn(async move { transcribe_voice_memo_with_ffmpeg(&s_clone, &photo, &wav) })
                    .await;
                match r {
                    Ok(_) => ok_count += 1,
                    Err(e) => last_err = Some(e.to_string()),
                }
                let _ = this.update(cx, |app, cx| {
                    app.voice_batch_done += 1;
                    if let Some(ref dir) = app.current_dir {
                        app.voice_batch_items = discover_folder_voice_memos(dir);
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |app, cx| {
                app.voice_batch_running = false;
                app.status_message = if let Some(err) = last_err {
                    format!("Batch transcription: {ok_count} succeeded · last error: {err}")
                } else {
                    format!("Batch transcription complete: {ok_count} voice memo(s) transcribed")
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn render_voice_transcription_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.show_voice_transcription_modal {
            return None;
        }
        let running = self.voice_batch_running;
        Some(
            div()
                .id("voice-tx-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000099))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_voice_transcription_modal = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("voice-tx-dialog")
                        .w(px(640.0))
                        .max_h(px(620.0))
                        .p_5()
                        .rounded_lg()
                        .bg(rgb(0x1b1b20))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(format!(
                                            "FFmpeg Whisper + Silero VAD Batch Transcription ({} WAVs)",
                                            self.voice_batch_items.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_1p5()
                                        .when(running, |r| {
                                            r.child(
                                                div()
                                                    .id("btn-vtx-cancel")
                                                    .px_2p5()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(0xe5484d))
                                                    .text_xs()
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.voice_batch_cancel
                                                            .store(true, Ordering::Relaxed);
                                                        cx.notify();
                                                    }))
                                                    .child(format!(
                                                        "Cancel ({}/{})",
                                                        self.voice_batch_done,
                                                        self.voice_batch_total
                                                    )),
                                            )
                                        })
                                        .when(!running, |r| {
                                            r.child(
                                                div()
                                                    .id("btn-vtx-run-all")
                                                    .px_3()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(ACCENT_BLUE))
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.start_batch_voice_transcription(cx);
                                                    }))
                                                    .child("Transcribe All Pending"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("btn-vtx-close")
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .text_xs()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.show_voice_transcription_modal = false;
                                                    cx.notify();
                                                }))
                                                .child("Close"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("vtx-list-scroll")
                                .flex_1()
                                .min_h(px(180.0))
                                .max_h(px(440.0))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .when(self.voice_batch_items.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .p_4()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("No same-stem .WAV voice memos found in the current folder."),
                                    )
                                })
                                .children(self.voice_batch_items.iter().enumerate().map(|(i, item)| {
                                    let p_name = item
                                        .photo_path
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("photo")
                                        .to_string();
                                    let w_name = item
                                        .wav_path
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("memo.wav")
                                        .to_string();
                                    let tr = item.existing_transcript.clone();
                                    let p_apply = item.photo_path.clone();
                                    let p_tx = item.photo_path.clone();
                                    let w_tx = item.wav_path.clone();
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!("vtx-row-{i}"))))
                                        .p_2p5()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(format!("{p_name}  ↔  {w_name}")),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_1()
                                                        .when_some(tr.clone(), |row, text| {
                                                            row.child(
                                                                div()
                                                                    .id(ElementId::Name(SharedString::from(
                                                                        format!("vtx-apply-{i}"),
                                                                    )))
                                                                    .px_2()
                                                                    .py(px(1.5))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x166534))
                                                                    .text_size(px(10.0))
                                                                    .text_color(rgb(0xffffff))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, _, cx| {
                                                                            let m = app
                                                                                .metadata_map
                                                                                .entry(p_apply.clone())
                                                                                .or_default();
                                                                            if m.description.trim().is_empty() {
                                                                                m.description = text.clone();
                                                                            } else if !m.description.contains(&text) {
                                                                                m.description = format!(
                                                                                    "{}\n{}",
                                                                                    m.description.trim(),
                                                                                    text
                                                                                );
                                                                            }
                                                                            let updated = m.clone();
                                                                            let ed = app.edits.get(&p_apply).cloned();
                                                                            app.enqueue_metadata_write(
                                                                                p_apply.clone(),
                                                                                updated,
                                                                                ed,
                                                                            );
                                                                            app.sync_form_from_selection();
                                                                            app.status_message =
                                                                                "Inserted voice transcript into Description"
                                                                                    .to_string();
                                                                            cx.notify();
                                                                        },
                                                                    ))
                                                                    .child("Insert → Description"),
                                                            )
                                                        })
                                                        .child(
                                                            div()
                                                                .id(ElementId::Name(SharedString::from(
                                                                    format!("vtx-one-{i}"),
                                                                )))
                                                                .px_2()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .bg(rgb(0x253858))
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(0xffffff))
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                                    app.transcribe_single_voice_memo(
                                                                        p_tx.clone(),
                                                                        w_tx.clone(),
                                                                        cx,
                                                                    );
                                                                }))
                                                                .child("Transcribe"),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(if tr.is_some() {
                                                    rgb(0x93c5fd)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .child(
                                                    tr.unwrap_or_else(|| "Pending transcription…".to_string()),
                                                ),
                                        )
                                })),
                        ),
                ),
        )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 5. Full-Screen Video Player & Video Still Extraction Modal
    // ─────────────────────────────────────────────────────────────────────────

    pub(crate) fn open_video_player_dialog(&mut self, cx: &mut Context<Self>) {
        self.show_video_player_modal = true;
        if self.video_active_path.is_none() {
            self.pick_video_file_for_player(cx);
        }
        cx.notify();
    }

    fn pick_video_file_for_player(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select Video File (.mp4, .mov, .mkv, .mxf)".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(vpath) = paths.into_iter().next()
            {
                let vp_probe = vpath.clone();
                let meta_res = cx
                    .background_executor()
                    .spawn(async move { probe_video_metadata(&vp_probe) })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.video_active_path = Some(vpath);
                    app.video_position_secs = 0.0;
                    app.video_playing = false;
                    match meta_res {
                        Ok(meta) => {
                            app.video_metadata = Some(meta);
                            app.seek_video_frame(0.0, cx);
                        }
                        Err(e) => {
                            app.status_message = format!("Video probe failed: {e}");
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn seek_video_frame(&mut self, ts_secs: f64, cx: &mut Context<Self>) {
        let Some(vpath) = self.video_active_path.clone() else {
            return;
        };
        let dur = self
            .video_metadata
            .as_ref()
            .map(|m| m.duration_secs)
            .unwrap_or(0.0);
        let clamped = if dur > 0.0 {
            ts_secs.clamp(0.0, dur)
        } else {
            ts_secs.max(0.0)
        };
        self.video_position_secs = clamped;
        self.video_frame_gen = self.video_frame_gen.wrapping_add(1);
        let frame_gen = self.video_frame_gen;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { extract_video_frame_bgra(&vpath, clamped, 1280) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.video_frame_gen == frame_gen {
                    match res {
                        Ok((bgra, w, h)) => {
                            app.video_current_frame =
                                bgra8_to_render_image(w, h, bgra).map(Arc::new);
                        }
                        Err(e) => {
                            app.status_message = format!("Video frame error: {e}");
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_video_playback(&mut self, cx: &mut Context<Self>) {
        self.video_playing = !self.video_playing;
        self.video_play_gen = self.video_play_gen.wrapping_add(1);
        let play_gen = self.video_play_gen;
        if self.video_playing {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(250))
                        .await;
                    let keep_going = this
                        .update(cx, |app, cx| {
                            if !app.show_video_player_modal
                                || !app.video_playing
                                || app.video_play_gen != play_gen
                            {
                                return false;
                            }
                            let dur = app
                                .video_metadata
                                .as_ref()
                                .map(|m| m.duration_secs)
                                .unwrap_or(0.0);
                            let next = app.video_position_secs + 0.25;
                            if dur > 0.0 && next >= dur {
                                app.video_playing = false;
                                app.seek_video_frame(dur, cx);
                                false
                            } else {
                                app.seek_video_frame(next, cx);
                                true
                            }
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    pub(in crate::app) fn render_video_player_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.show_video_player_modal {
            return None;
        }
        let vname = self
            .video_active_path
            .as_ref()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()))
            .unwrap_or("No video loaded")
            .to_string();
        let meta = self.video_metadata.clone();
        let dur = meta.as_ref().map(|m| m.duration_secs).unwrap_or(0.0);
        let fps = meta.as_ref().map(|m| m.fps).unwrap_or(25.0).max(1.0);
        let pos = self.video_position_secs;
        let frac = if dur > 0.0 {
            (pos / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let frame = self.video_current_frame.clone();
        let playing = self.video_playing;
        let still_fmt = self.video_still_format;

        Some(
            div()
                .id("video-player-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x050507ee))
                .flex()
                .flex_col()
                .p_4()
                .gap_3()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Top bar
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(format!("Video Player & Still Extraction — {vname}")),
                                )
                                .when_some(meta, |row, m| {
                                    row.child(
                                        div()
                                            .px_2()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(rgb(0x222530))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x93c5fd))
                                            .child(format!(
                                                "{}×{} · {:.2} fps · {}",
                                                m.width, m.height, m.fps, m.video_codec
                                            )),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .id("btn-vid-open")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.pick_video_file_for_player(cx);
                                        }))
                                        .child("Open Video…"),
                                )
                                .child(
                                    div()
                                        .id("btn-vid-close")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.video_playing = false;
                                            app.show_video_player_modal = false;
                                            cx.notify();
                                        }))
                                        .child("Close (Esc)"),
                                ),
                        ),
                )
                // Full-screen video frame canvas
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .rounded_md()
                        .bg(rgb(0x000000))
                        .border_1()
                        .border_color(rgb(0x26262e))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .when_some(frame, |d, im| {
                            d.child(img(im).size_full().object_fit(ObjectFit::Contain))
                        })
                        .when(self.video_current_frame.is_none(), |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Choose a video file to play back and scrub frame-accurate stills via FFmpeg."),
                            )
                        }),
                )
                // Scrubbing timeline bar (10 clickable percentage jump segments + progress indicator)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .w_full()
                                .h(px(18.0))
                                .rounded_sm()
                                .bg(rgb(0x1b1d24))
                                .border_1()
                                .border_color(rgb(0x2f3340))
                                .relative()
                                .overflow_hidden()
                                .flex()
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(relative(frac))
                                        .bg(rgba(0x3b82f688)),
                                )
                                .children((0..20).map(|step| {
                                    let target_frac = (step as f64 + 0.5) / 20.0;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "vid-scrub-{step}"
                                        ))))
                                        .flex_1()
                                        .h_full()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.video_playing = false;
                                            app.seek_video_frame(dur * target_frac, cx);
                                        }))
                                })),
                        )
                        // Transport & Still Extraction controls
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("btn-vid-play")
                                                .px_3()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.toggle_video_playback(cx);
                                                }))
                                                .child(if playing { "Pause" } else { "Play" }),
                                        )
                                        .children(
                                            [
                                                ("-5s", -5.0_f64),
                                                ("-1s", -1.0_f64),
                                                ("-1f", -1.0 / fps),
                                                ("+1f", 1.0 / fps),
                                                ("+1s", 1.0_f64),
                                                ("+5s", 5.0_f64),
                                            ]
                                            .into_iter()
                                            .map(|(lbl, delta)| {
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("vid-step-{lbl}"),
                                                    )))
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_SUBTLE))
                                                    .text_xs()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        app.video_playing = false;
                                                        let t = app.video_position_secs + delta;
                                                        app.seek_video_frame(t, cx);
                                                    }))
                                                    .child(lbl)
                                            }),
                                        )
                                        .child(
                                            div()
                                                .ml_2()
                                                .text_xs()
                                                .text_color(rgb(0x93c5fd))
                                                .child(format!(
                                                    "{} / {}",
                                                    format_timecode(pos),
                                                    format_timecode(dur)
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .children(VideoStillFormat::ALL.into_iter().map(|fmt| {
                                            let active = still_fmt == fmt;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "vid-sfmt-{fmt:?}"
                                                ))))
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(if active {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .text_xs()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.video_still_format = fmt;
                                                    cx.notify();
                                                }))
                                                .child(fmt.label())
                                        }))
                                        .child(
                                            div()
                                                .id("btn-vid-extract-still")
                                                .px_3()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_GREEN))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x052e16))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    let Some(vp) = app.video_active_path.clone() else {
                                                        return;
                                                    };
                                                    let dest = app
                                                        .current_dir
                                                        .clone()
                                                        .or_else(|| vp.parent().map(Path::to_path_buf))
                                                        .unwrap_or_else(|| PathBuf::from("."));
                                                    let ts = app.video_position_secs;
                                                    let fmt = app.video_still_format;
                                                    let wh = window.window_handle();
                                                    cx.spawn(async move |this, cx| {
                                                        let r = cx
                                                            .background_executor()
                                                            .spawn(async move {
                                                                save_video_still(&vp, ts, &dest, fmt)
                                                            })
                                                            .await;
                                                        let _ = cx.update_window(wh, |_, window, cx| {
                                                            let _ = this.update(cx, |app, cx| {
                                                                match r {
                                                                    Ok(saved) => {
                                                                        app.status_message = format!(
                                                                            "Extracted video still → {}",
                                                                            saved
                                                                                .file_name()
                                                                                .and_then(|s| s.to_str())
                                                                                .unwrap_or("still")
                                                                        );
                                                                        if let Some(d) = app.current_dir.clone() {
                                                                            app.load_directory(d, window, cx);
                                                                        }
                                                                    }
                                                                    Err(e) => {
                                                                        app.status_message = format!(
                                                                            "Still extraction failed: {e}"
                                                                        );
                                                                    }
                                                                }
                                                                cx.notify();
                                                            });
                                                        });
                                                    })
                                                    .detach();
                                                }))
                                                .child("Extract Still to Folder"),
                                        ),
                                ),
                        ),
                ),
        )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 6. Web Import / Web Downloads Modal (`WebImportView`)
    // ─────────────────────────────────────────────────────────────────────────

    pub(crate) fn open_web_import_modal(&mut self, cx: &mut Context<Self>) {
        self.web_import_history = load_web_import_history();
        self.show_web_import_modal = true;
        self.active_input = Some(InputFieldId::WebImportUrl);
        cx.notify();
    }

    fn run_web_import_discovery(&mut self, cx: &mut Context<Self>) {
        let raw = self.web_import_url_buf.value.clone();
        if raw.trim().is_empty() || self.web_import_busy {
            return;
        }
        self.web_import_busy = true;
        self.status_message = "Discovering images from URL…".to_string();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { discover_web_import_candidates(&raw) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.web_import_busy = false;
                match res {
                    Ok(cands) => {
                        app.status_message = format!("Found {} downloadable image(s)", cands.len());
                        app.web_import_candidates = cands;
                    }
                    Err(e) => {
                        app.status_message = format!("Web discovery failed: {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_web_import_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.web_import_busy {
            return;
        }
        let urls: Vec<String> = self
            .web_import_candidates
            .iter()
            .filter(|c| c.selected)
            .map(|c| c.url.clone())
            .collect();
        if urls.is_empty() {
            return;
        }
        let dest = self
            .current_dir
            .clone()
            .or_else(dirs::download_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        self.web_import_busy = true;
        self.status_message = format!("Downloading {} image(s)…", urls.len());
        cx.notify();

        let wh = window.window_handle();
        cx.spawn(async move |this, cx| {
            let mut imported = Vec::new();
            let mut last_err = None;
            for url in urls {
                let d = dest.clone();
                let r = cx
                    .background_executor()
                    .spawn(async move { download_web_image(&url, &d) })
                    .await;
                match r {
                    Ok(rec) => imported.push(rec),
                    Err(e) => last_err = Some(e.to_string()),
                }
            }
            let _ = cx.update_window(wh, |_, window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.web_import_busy = false;
                    let count = imported.len();
                    for rec in imported {
                        app.web_import_history.records.insert(0, rec);
                    }
                    if app.web_import_history.records.len() > 100 {
                        app.web_import_history.records.truncate(100);
                    }
                    let _ = save_web_import_history(&app.web_import_history);
                    if count > 0
                        && let Some(d) = app.current_dir.clone()
                    {
                        app.load_directory(d, window, cx);
                    }
                    app.status_message = if let Some(err) = last_err {
                        format!("Web Import: {count} saved · error: {err}")
                    } else {
                        format!("Web Import complete: {count} image(s) saved with XMP provenance")
                    };
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(in crate::app) fn render_web_import_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.show_web_import_modal {
            return None;
        }
        let focused = self.active_input == Some(InputFieldId::WebImportUrl);
        let sel_count = self.web_import_candidates.iter().filter(|c| c.selected).count();
        let busy = self.web_import_busy;

        Some(
            div()
                .id("web-import-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000099))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_web_import_modal = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("web-import-dialog")
                        .w(px(640.0))
                        .max_h(px(660.0))
                        .p_5()
                        .rounded_lg()
                        .bg(rgb(0x1b1b20))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Web Import & Downloads (with XMP Source Provenance)"),
                                )
                                .child(
                                    div()
                                        .id("btn-wi-close")
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.show_web_import_modal = false;
                                            cx.notify();
                                        }))
                                        .child("Close"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .id("wi-url-input")
                                        .flex_1()
                                        .h(px(30.0))
                                        .px_2p5()
                                        .rounded_sm()
                                        .bg(rgb(0x141418))
                                        .border_1()
                                        .border_color(if focused {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|app, _, _, cx| {
                                                app.active_input = Some(InputFieldId::WebImportUrl);
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            if self.web_import_url_buf.value.is_empty() && !focused {
                                                div()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child("Paste image URL or webpage URL (https://…)")
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(
                                                        self.web_import_url_buf
                                                            .display_with_caret(focused),
                                                    )
                                                    .into_any_element()
                                            },
                                        ),
                                )
                                .child(
                                    div()
                                        .id("btn-wi-discover")
                                        .px_3()
                                        .h(px(30.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.run_web_import_discovery(cx);
                                        }))
                                        .child(if busy { "Working…" } else { "Discover" }),
                                ),
                        )
                        .when(!self.web_import_candidates.is_empty(), |col| {
                            col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(format!(
                                                "Discovered {} candidate(s) · {sel_count} selected",
                                                self.web_import_candidates.len()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("btn-wi-download")
                                            .px_3()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(ACCENT_GREEN))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x052e16))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.run_web_import_selected(window, cx);
                                            }))
                                            .child(format!("Import Selected ({sel_count})")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("wi-cands-scroll")
                                    .max_h(px(220.0))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(self.web_import_candidates.iter().enumerate().map(
                                        |(ci, c)| {
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "wi-cand-{ci}"
                                                ))))
                                                .px_2p5()
                                                .py_1p5()
                                                .rounded_sm()
                                                .bg(if c.selected {
                                                    rgb(0x213046)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if c.selected {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    if let Some(item) =
                                                        app.web_import_candidates.get_mut(ci)
                                                    {
                                                        item.selected = !item.selected;
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(format!(
                                                            "{} {}",
                                                            if c.selected { "☑" } else { "☐" },
                                                            c.label
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .child(c.url.clone()),
                                                )
                                        },
                                    )),
                            )
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(format!(
                                    "Recent Web Downloads ({})",
                                    self.web_import_history.records.len()
                                )),
                        )
                        .child(
                            div()
                                .id("wi-hist-scroll")
                                .max_h(px(160.0))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(self.web_import_history.records.iter().take(15).map(|r| {
                                    div()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(0x16161b))
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!(
                                            "{} ({} KB) ← {}",
                                            Path::new(&r.saved_path)
                                                .file_name()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or("file"),
                                            r.byte_size / 1024,
                                            r.source_url
                                        ))
                                })),
                        ),
                ),
        )
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 7. Jersey / Bib OCR & Clothing Feature Matching Confirmation Modal
    // ─────────────────────────────────────────────────────────────────────────

    pub(crate) fn run_jersey_and_clothing_scan(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        let clusters = self.face_db.clusters.clone();
        let detections = self.face_db.detections.clone();
        let teams = self.team_store.teams.clone();
        let match_setup = self.match_setup.clone();

        if detections.is_empty() {
            self.status_message = "Run Face Scan first before scanning jerseys & clothing".to_string();
            cx.notify();
            return;
        }

        // Compute clothing signatures for named clusters and match unnamed clusters + torso jersey contrast
        let mut named_sigs: Vec<(String, crate::ai_masking::ClothingSignature)> = Vec::new();
        let mut cache_imgs: HashMap<String, RgbImage> = HashMap::new();

        for cl in &clusters {
            if let Some(ref name) = cl.name
                && !cl.ignored
            {
                for &fid in cl.face_ids.iter().take(2) {
                    if let Some(det) = detections.iter().find(|d| d.id == fid) {
                        let rgb = cache_imgs
                            .entry(det.photo_name.clone())
                            .or_insert_with(|| {
                                let p = dir.join(&det.photo_name);
                                crate::decoder::RawlerDecoder
                                    .load_preview_dynamic(&p, 512)
                                    .map(|d| d.to_rgb8())
                                    .unwrap_or_else(|_| RgbImage::new(16, 16))
                            });
                        named_sigs.push((name.clone(), extract_clothing_signature(rgb, det.bbox)));
                    }
                }
            }
        }

        let mut candidates = Vec::new();
        for cl in &clusters {
            if cl.name.is_some() || cl.ignored {
                continue;
            }
            let Some(&fid) = cl.face_ids.first() else {
                continue;
            };
            let Some(det) = detections.iter().find(|d| d.id == fid) else {
                continue;
            };
            let p = dir.join(&det.photo_name);
            let rgb = cache_imgs
                .entry(det.photo_name.clone())
                .or_insert_with(|| {
                    crate::decoder::RawlerDecoder
                        .load_preview_dynamic(&p, 512)
                        .map(|d| d.to_rgb8())
                        .unwrap_or_else(|_| RgbImage::new(16, 16))
                });
            let sig = extract_clothing_signature(rgb, det.bbox);
            let contrast = detect_jersey_contrast_score(rgb, det.bbox);

            let best_clothing = named_sigs
                .iter()
                .map(|(n, s)| (n.clone(), clothing_cosine_similarity(&sig, s)))
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

            // Check if filename or caption contains a bib hint, or use active roster suggestion
            let existing_desc = self
                .metadata_map
                .get(&p)
                .map(|m| m.description.as_str())
                .unwrap_or("");
            let detected_num = parse_jersey_digits(existing_desc).unwrap_or_default();
            let roster_match = if !detected_num.is_empty() {
                match_jersey_against_rosters(&detected_num, &teams, Some(&match_setup))
                    .into_iter()
                    .next()
            } else {
                best_clothing.and_then(|(n, sim)| {
                    (sim >= 0.72).then_some(crate::ai_masking::RosterJerseyMatch {
                        team_name: format!("Clothing match {:.0}%", sim * 100.0),
                        player_name: n,
                        jersey_number: String::new(),
                        from_active_match: true,
                    })
                })
            };

            if roster_match.is_some() || contrast >= 0.30 {
                candidates.push(JerseyScanCandidate {
                    photo_path: p,
                    face_id: det.id,
                    cluster_id: cl.id,
                    torso_box: crate::ai_masking::torso_roi_for_face(det.bbox),
                    detected_number: detected_num,
                    confidence: contrast,
                    suggested_player: roster_match,
                    confirmed: false,
                    rejected: false,
                });
            }
        }

        self.jersey_scan_candidates = candidates;
        self.show_jersey_scan_modal = true;
        self.status_message = format!(
            "Jersey & Clothing Scan found {} candidate(s) for confirmation",
            self.jersey_scan_candidates.len()
        );
        cx.notify();
    }

    pub(in crate::app) fn render_jersey_scan_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.show_jersey_scan_modal {
            return None;
        }
        Some(
            div()
                .id("jersey-scan-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000099))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_jersey_scan_modal = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("jersey-scan-dialog")
                        .w(px(620.0))
                        .max_h(px(620.0))
                        .p_5()
                        .rounded_lg()
                        .bg(rgb(0x1b1b20))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(format!(
                                            "Jersey OCR & Clothing Match Confirmation ({})",
                                            self.jersey_scan_candidates.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .id("btn-js-close")
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.show_jersey_scan_modal = false;
                                            cx.notify();
                                        }))
                                        .child("Done"),
                                ),
                        )
                        .child(
                            div()
                                .id("js-list-scroll")
                                .max_h(px(460.0))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .when(self.jersey_scan_candidates.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .p_4()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("No unnamed athlete torso candidates found. Name at least one face or configure Match Setup rosters to match jerseys & kit clothing."),
                                    )
                                })
                                .children(self.jersey_scan_candidates.iter().enumerate().map(|(ci, cand)| {
                                    let fname = cand
                                        .photo_path
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("photo")
                                        .to_string();
                                    let cluster_id = cand.cluster_id;
                                    let suggested = cand.suggested_player.clone();
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!("js-row-{ci}"))))
                                        .p_2p5()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(if cand.confirmed {
                                            rgb(ACCENT_GREEN)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(format!(
                                                            "{fname} · Cluster #{cluster_id}{}",
                                                            if cand.detected_number.is_empty() {
                                                                String::new()
                                                            } else {
                                                                format!(" · Bib #{}", cand.detected_number)
                                                            }
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(
                                                            suggested
                                                                .as_ref()
                                                                .map(|m| {
                                                                    format!(
                                                                        "Suggested: {} ({})",
                                                                        m.player_name, m.team_name
                                                                    )
                                                                })
                                                                .unwrap_or_else(|| {
                                                                    format!(
                                                                        "Torso contrast {:.0}% (no roster match yet)",
                                                                        cand.confidence * 100.0
                                                                    )
                                                                }),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap_1()
                                                .when_some(suggested, |row, m| {
                                                    let pname = m.player_name;
                                                    row.child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("js-confirm-{ci}"),
                                                            )))
                                                            .px_2p5()
                                                            .py_1()
                                                            .rounded_sm()
                                                            .bg(rgb(ACCENT_GREEN))
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(rgb(0x052e16))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                if let Some(cl) = app
                                                                    .face_db
                                                                    .clusters
                                                                    .iter_mut()
                                                                    .find(|c| c.id == cluster_id)
                                                                {
                                                                    cl.name = Some(pname.clone());
                                                                }
                                                                if let Some(dir) = app.current_dir.clone() {
                                                                    let _ = app.face_db.save(&dir);
                                                                }
                                                                if let Some(c) = app.jersey_scan_candidates.get_mut(ci) {
                                                                    c.confirmed = true;
                                                                }
                                                                app.status_message =
                                                                    format!("Confirmed cluster #{cluster_id} → {pname}");
                                                                cx.notify();
                                                            }))
                                                            .child("Confirm & Name"),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("js-reject-{ci}"),
                                                        )))
                                                        .px_2()
                                                        .py_1()
                                                        .rounded_sm()
                                                        .bg(rgb(0x2a2a32))
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            if ci < app.jersey_scan_candidates.len() {
                                                                app.jersey_scan_candidates.remove(ci);
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child("Skip"),
                                                ),
                                        )
                                })),
                        ),
                ),
        )
    }
}
