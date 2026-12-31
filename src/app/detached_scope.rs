use super::*;
use gpui::{Context, Entity, FocusHandle, Render, Subscription, Window};

/// Which workspace & pixel source a detached scope window observes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetachedScopeContext {
    Develop,
    AnalysisFullImage,
    AnalysisSelection,
}

/// Unique identity for a pop-out standalone scope window (at most one open per `(context, mode)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DetachedScopeWindowId {
    pub context: DetachedScopeContext,
    pub mode: ScopeMode,
}

impl DetachedScopeWindowId {
    pub fn window_title(self) -> String {
        match self.context {
            DetachedScopeContext::Develop => format!("Develop — {}", self.mode.full_label()),
            DetachedScopeContext::AnalysisFullImage => {
                format!("Analysis — {}", self.mode.full_label())
            }
            DetachedScopeContext::AnalysisSelection => {
                format!("Analysis Selection — {}", self.mode.full_label())
            }
        }
    }

    pub fn default_content_size(self) -> (f32, f32) {
        match self.mode {
            ScopeMode::Waveform | ScopeMode::Parade | ScopeMode::Histogram => (720.0, 420.0),
            ScopeMode::Vectorscope | ScopeMode::Chromaticity => (540.0, 540.0),
        }
    }

    #[allow(dead_code)]
    pub fn minimum_content_size(self) -> (f32, f32) {
        match self.mode {
            ScopeMode::Waveform | ScopeMode::Parade | ScopeMode::Histogram => (320.0, 220.0),
            ScopeMode::Vectorscope | ScopeMode::Chromaticity => (280.0, 280.0),
        }
    }

    pub fn render_pixel_size(self) -> (u32, u32) {
        match self.mode {
            ScopeMode::Vectorscope | ScopeMode::Chromaticity => (512, 512),
            _ => (640, 384),
        }
    }
}

/// Aspect-preserving sizing helper matching SwiftUI `DetachedScopeSizing`:
/// Vectorscope and Chromaticity stay square (`min(w, h)`) while Waveforms/Parades fill.
pub struct DetachedScopeSizing;

impl DetachedScopeSizing {
    pub fn content_size(mode: ScopeMode, available_width: f32, available_height: f32) -> (f32, f32) {
        let w = available_width.max(0.0);
        let h = available_height.max(0.0);
        match mode {
            ScopeMode::Vectorscope | ScopeMode::Chromaticity => {
                let side = w.min(h);
                (side, side)
            }
            _ => (w, h),
        }
    }
}

/// Computes the clamped output backing-pixel dimensions for a CPU-rendered scope viewport
/// (matching SwiftUI `ScopeRenderRequest.outputPixelSize`, clamping each axis independently to 2048px).
#[allow(dead_code)]
pub fn scope_output_pixel_size(
    width_pt: f32,
    height_pt: f32,
    backing_scale: f32,
) -> Option<(u32, u32)> {
    if width_pt <= 0.0 || height_pt <= 0.0 {
        return None;
    }
    let scale = backing_scale.max(1.0);
    let pw = (width_pt * scale).round().clamp(1.0, 2048.0);
    let ph = (height_pt * scale).round().clamp(1.0, 2048.0);
    Some((pw as u32, ph as u32))
}

/// Geometry metrics for waveform/parade guide-line label overlays, aligned to either a fixed
/// 720×720 stretched GPU texture (`is_gpu_stretched = true`) or backing-pixel CPU renders
/// (`is_gpu_stretched = false`). Matches SwiftUI `ScopeLabelsOverlay.LayoutMetrics`.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeLabelLayoutMetrics {
    pub label_margin: f32,
    pub vertical_margin: f32,
    pub font_size: f32,
}

impl ScopeLabelLayoutMetrics {
    #[allow(dead_code)]
    pub fn compute(
        width_pt: f32,
        height_pt: f32,
        display_scale: f32,
        is_gpu_stretched: bool,
    ) -> Self {
        if width_pt <= 0.0 || height_pt <= 0.0 {
            return Self {
                label_margin: 0.0,
                vertical_margin: 0.0,
                font_size: 8.0,
            };
        }
        let width_scale = width_pt / 720.0;
        let font_size = (20.0 * width_scale).max(8.0);
        if is_gpu_stretched {
            // Fixed 720×720 GPU texture (labelMargin=68, verticalMargin=16) blitted stretched.
            return Self {
                label_margin: (68.0 / 720.0) * width_pt,
                vertical_margin: (16.0 / 720.0) * height_pt,
                font_size,
            };
        }
        let (pw, ph) =
            scope_output_pixel_size(width_pt, height_pt, display_scale).unwrap_or((720, 720));
        let pw_f = pw.max(1) as f32;
        let ph_f = ph.max(1) as f32;
        let px_scale = pw_f / 720.0;
        let px_label_margin = ((68.0 * px_scale) as i32).max(24) as f32;
        let px_vertical_margin = ((16.0 * px_scale) as i32).max(4) as f32;
        Self {
            label_margin: px_label_margin * (width_pt / pw_f),
            vertical_margin: px_vertical_margin * (height_pt / ph_f),
            font_size,
        }
    }
}

/// Standalone resizable window rendering a single live scope (Develop or Analysis).
pub struct DetachedScopeWindow {
    app: Entity<PhotoApp>,
    _app_sub: Subscription,
    focus_handle: FocusHandle,
    id: DetachedScopeWindowId,
}

impl DetachedScopeWindow {
    pub fn new(
        app: Entity<PhotoApp>,
        id: DetachedScopeWindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let _app_sub = cx.observe(&app, |_, _, cx| {
            cx.notify();
        });
        Self {
            app,
            _app_sub,
            focus_handle,
            id,
        }
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" || crate::keyboard::is_command_chord(&event.keystroke, "w") {
            cx.stop_propagation();
            let id = self.id;
            self.app.update(cx, |app, cx| {
                app.detached_scope_windows.remove(&id);
                cx.notify();
            });
            window.remove_window();
        }
    }
}

impl Render for DetachedScopeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (scope_img, is_hdr, show_clipping, has_selection, scope_scale) = {
            let a = self.app.read(cx);
            let img = a.detached_scope_image_for(self.id);
            (
                img,
                a.scope_scale != ScopeScale::Sdr,
                a.show_clipping_overlay,
                a.analysis_region.is_some(),
                a.scope_scale,
            )
        };
        let vp = window.viewport_size();
        let avail_w: f32 = vp.width.into();
        let avail_h: f32 = vp.height.into();
        let (cw, ch) = DetachedScopeSizing::content_size(
            self.id.mode,
            (avail_w - 16.0).max(64.0),
            (avail_h - 16.0).max(64.0),
        );
        let empty_text = if self.id.context == DetachedScopeContext::AnalysisSelection && !has_selection
        {
            "No selection"
        } else {
            "No image"
        };
        let show_scale_badge = self.id.context == DetachedScopeContext::Develop
            && matches!(self.id.mode, ScopeMode::Waveform | ScopeMode::Parade);
        let show_clipped_badge = self.id.context == DetachedScopeContext::Develop && show_clipping;
        let _ = scope_scale;

        div()
            .id("detached-scope-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(0x000000))
            .p_2()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(
                div()
                    .w(px(cw))
                    .h(px(ch))
                    .bg(rgb(0x000000))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match scope_img {
                        Some(sc) => img(sc)
                            .size_full()
                            .object_fit(ObjectFit::Fill)
                            .into_any_element(),
                        None => div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(empty_text)
                            .into_any_element(),
                    }),
            )
            .when(show_scale_badge || show_clipped_badge, |root| {
                root.child(
                    div()
                        .absolute()
                        .top_2p5()
                        .right_2p5()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when(show_clipped_badge, |row| {
                            row.child(
                                div()
                                    .px_1p5()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(rgba(0x000000a8))
                                    .text_size(px(10.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(ACCENT_ORANGE))
                                    .child("Clipped"),
                            )
                        })
                        .when(show_scale_badge, |row| {
                            row.child(
                                div()
                                    .px_1p5()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(rgba(0x000000a8))
                                    .text_size(px(10.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if is_hdr {
                                        rgb(ACCENT_ORANGE)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .child(if is_hdr { "HDR" } else { "SDR" }),
                            )
                        }),
                )
            })
    }
}

impl PhotoApp {
    pub(super) fn is_detached_scope_open(&self, id: DetachedScopeWindowId) -> bool {
        self.detached_scope_windows.contains_key(&id)
    }

    pub(super) fn detached_scope_image_for(
        &self,
        id: DetachedScopeWindowId,
    ) -> Option<Arc<RenderImage>> {
        if let Some(hi) = self.detached_scope_images.get(&id) {
            return Some(hi.clone());
        }
        match id.context {
            DetachedScopeContext::Develop => self.develop_multi_scope_images.get(&id.mode).cloned(),
            DetachedScopeContext::AnalysisFullImage => {
                self.analysis_multi_scope_images.get(&id.mode).cloned()
            }
            DetachedScopeContext::AnalysisSelection => match id.mode {
                ScopeMode::Waveform => self.analysis_selection_waveform.clone(),
                ScopeMode::Vectorscope => self.analysis_selection_vectorscope.clone(),
                _ => None,
            },
        }
    }

    /// Toggle a detached scope window: closes it if already open, otherwise opens a standalone window.
    pub(super) fn toggle_detached_scope_window(
        &mut self,
        id: DetachedScopeWindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.detached_scope_windows.remove(&id) {
            let _ = handle.update(cx, |_, win, _| {
                win.remove_window();
            });
            if let Some(old) = self.detached_scope_images.remove(&id) {
                let _ = window.drop_image(old);
            }
            cx.notify();
            return;
        }

        let app_entity = cx.entity();
        let (dw, dh) = id.default_content_size();
        let cascade = (self.detached_scope_windows.len() % 6) as f32 * 28.0;
        let mut bounds = Bounds::centered(None, size(px(dw), px(dh)), cx);
        bounds.origin.x += px(cascade);
        bounds.origin.y += px(cascade);
        let title = id.window_title();
        let title_for_cb = title.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            ..Default::default()
        };
        let open_task = cx.open_window(options, move |win, cx| {
            win.set_window_title(&title_for_cb);
            cx.new(|cx| DetachedScopeWindow::new(app_entity, id, win, cx))
        });

        // Pre-render a crisp detached image from current source right away
        self.refresh_detached_scope_image(id, window);

        cx.spawn(async move |this, cx| {
            if let Ok(handle) = open_task.await {
                let _ = this.update(cx, |app, cx| {
                    app.detached_scope_windows.insert(id, handle);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn close_detached_scopes_in(
        &mut self,
        context: DetachedScopeContext,
        cx: &mut Context<Self>,
    ) {
        let matching: Vec<DetachedScopeWindowId> = self
            .detached_scope_windows
            .keys()
            .copied()
            .filter(|id| id.context == context)
            .collect();
        for id in matching {
            if let Some(handle) = self.detached_scope_windows.remove(&id) {
                let _ = handle.update(cx, |_, win, _| {
                    win.remove_window();
                });
            }
            self.detached_scope_images.remove(&id);
        }
    }

    #[allow(dead_code)]
    pub(super) fn close_all_detached_scopes(&mut self, cx: &mut Context<Self>) {
        let all: Vec<DetachedScopeWindowId> = self.detached_scope_windows.keys().copied().collect();
        for id in all {
            if let Some(handle) = self.detached_scope_windows.remove(&id) {
                let _ = handle.update(cx, |_, win, _| {
                    win.remove_window();
                });
            }
        }
        self.detached_scope_images.clear();
    }

    pub(super) fn refresh_detached_scope_image(
        &mut self,
        id: DetachedScopeWindowId,
        window: &mut Window,
    ) {
        let (rw, rh) = id.render_pixel_size();
        match id.context {
            DetachedScopeContext::Develop => {
                if let Some(ref lin) = self.rendered_hdr_linear {
                    let headroom = self.current_edits().hdr_headroom_stops;
                    let bgra = render_hdr_scope_bgra8(
                        lin,
                        id.mode,
                        self.scope_scale,
                        headroom,
                        rw,
                        rh,
                    );
                    if let Some(img) = bgra8_to_render_image(rw, rh, bgra)
                        && let Some(old) = self.detached_scope_images.insert(id, Arc::new(img))
                    {
                        let _ = window.drop_image(old);
                    }
                } else if let Some((ref bgra_src, sw, sh)) = self.last_develop_scope_bgra {
                    let bgra = render_scope_bgra8(bgra_src, sw, sh, id.mode, rw, rh);
                    if let Some(img) = bgra8_to_render_image(rw, rh, bgra)
                        && let Some(old) = self.detached_scope_images.insert(id, Arc::new(img))
                    {
                        let _ = window.drop_image(old);
                    }
                }
            }
            DetachedScopeContext::AnalysisFullImage => {
                if let Some((ref bgra_src, sw, sh)) = self.analysis_scope_full_bgra {
                    let bgra = render_scope_bgra8(bgra_src, sw, sh, id.mode, rw, rh);
                    if let Some(img) = bgra8_to_render_image(rw, rh, bgra)
                        && let Some(old) = self.detached_scope_images.insert(id, Arc::new(img))
                    {
                        let _ = window.drop_image(old);
                    }
                }
            }
            DetachedScopeContext::AnalysisSelection => {
                if let Some((ref bgra_src, sw, sh)) = self.analysis_scope_selection_bgra {
                    let bgra = render_scope_bgra8(bgra_src, sw, sh, id.mode, rw, rh);
                    if let Some(img) = bgra8_to_render_image(rw, rh, bgra)
                        && let Some(old) = self.detached_scope_images.insert(id, Arc::new(img))
                    {
                        let _ = window.drop_image(old);
                    }
                } else if let Some(old) = self.detached_scope_images.remove(&id) {
                    let _ = window.drop_image(old);
                }
            }
        }
    }

    pub(super) fn refresh_open_detached_scopes_in(
        &mut self,
        context: DetachedScopeContext,
        window: &mut Window,
    ) {
        let ids: Vec<DetachedScopeWindowId> = self
            .detached_scope_windows
            .keys()
            .copied()
            .filter(|id| id.context == context)
            .collect();
        for id in ids {
            self.refresh_detached_scope_image(id, window);
        }
    }

    pub(super) fn render_detached_scope_btn(
        &self,
        id_prefix: &'static str,
        window_id: DetachedScopeWindowId,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_open = self.is_detached_scope_open(window_id);
        let tip = if is_open {
            format!("Close {} window", window_id.mode.full_label())
        } else {
            format!("Open {} in separate window", window_id.mode.full_label())
        };
        div()
            .id(ElementId::Name(SharedString::from(format!(
                "{id_prefix}-popout-{:?}-{:?}",
                window_id.context, window_id.mode
            ))))
            .px(px(3.0))
            .py(px(1.5))
            .rounded_sm()
            .bg(if is_open {
                rgb(0x1f3254)
            } else {
                rgb(0x212126)
            })
            .hover(|s| s.bg(if is_open { rgb(0x28416e) } else { rgb(BG_CARD_HOVER) }))
            .flex()
            .items_center()
            .gap(px(2.0))
            .cursor_pointer()
            .tooltip(make_tooltip(tip))
            .on_click(cx.listener(move |app, _, window, cx| {
                app.toggle_detached_scope_window(window_id, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    app.open_detached_scope_menu(window_id, ev.position, window, cx);
                }),
            )
            .child(icons::icon(
                icons::POPOUT_WINDOW,
                10.5,
                if is_open { 0x60a5fa } else { TEXT_MUTED },
            ))
            .when(is_open, |row| {
                row.child(icons::icon(icons::CLOSE_X, 7.5, 0x60a5fa))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_scope_sizing_keeps_vectorscope_and_chromaticity_square() {
        assert_eq!(
            DetachedScopeSizing::content_size(ScopeMode::Waveform, 900.0, 500.0),
            (900.0, 500.0)
        );
        assert_eq!(
            DetachedScopeSizing::content_size(ScopeMode::Parade, 900.0, 500.0),
            (900.0, 500.0)
        );
        assert_eq!(
            DetachedScopeSizing::content_size(ScopeMode::Vectorscope, 900.0, 500.0),
            (500.0, 500.0)
        );
        assert_eq!(
            DetachedScopeSizing::content_size(ScopeMode::Chromaticity, 900.0, 500.0),
            (500.0, 500.0)
        );
    }

    #[test]
    fn detached_scope_window_titles_match_contexts() {
        assert_eq!(
            DetachedScopeWindowId {
                context: DetachedScopeContext::Develop,
                mode: ScopeMode::Waveform
            }
            .window_title(),
            "Develop — Waveform"
        );
        assert_eq!(
            DetachedScopeWindowId {
                context: DetachedScopeContext::AnalysisFullImage,
                mode: ScopeMode::Parade
            }
            .window_title(),
            "Analysis — RGB Parade"
        );
        assert_eq!(
            DetachedScopeWindowId {
                context: DetachedScopeContext::AnalysisSelection,
                mode: ScopeMode::Vectorscope
            }
            .window_title(),
            "Analysis Selection — Vectorscope"
        );
    }

    #[test]
    fn scope_label_metrics_align_gpu_vertical_margin_to_height_and_cpu_margins_to_backing_pixels() {
        // Wide detached GPU scope (1440×500): vertical_margin scales with height (16/720 * 500 = 11.11pt),
        // not width (32pt).
        let gpu_wide = ScopeLabelLayoutMetrics::compute(1440.0, 500.0, 2.0, true);
        assert!((gpu_wide.vertical_margin - (16.0 / 720.0 * 500.0)).abs() < 0.01);
        assert!((gpu_wide.label_margin - (68.0 / 720.0 * 1440.0)).abs() < 0.01);

        // Narrow Retina CPU selection mini-scope (180×128 pt @ 2× -> 360×256 px):
        // CPU label_margin is 34 px -> 17 pt (not clamped to 24 pt).
        let cpu_mini = ScopeLabelLayoutMetrics::compute(180.0, 128.0, 2.0, false);
        assert!((cpu_mini.label_margin - 17.0).abs() < 0.5);
        assert!((cpu_mini.vertical_margin - 4.0).abs() < 0.5);

        // Wide Retina CPU detached scope (1440×500 pt @ 2× -> clamped to 2048 px wide):
        // vertical_margin stays bounded by the clamped 2048 px render (< 25 pt).
        let cpu_wide = ScopeLabelLayoutMetrics::compute(1440.0, 500.0, 2.0, false);
        assert!(cpu_wide.vertical_margin < 25.0);
    }
}
