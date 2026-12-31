//! Off-thread Develop preview rendering.
//!
//! `reprocess_preview` snapshots everything a frame needs into a [`PreviewJob`] and renders it on
//! the background executor, so slider drags never block the UI thread. At most one render is in
//! flight: requests that arrive meanwhile collapse into a single follow-up render of the latest
//! state (latest wins), so the preview never falls behind the pointer by a queue of stale frames.
//!
//! The geometry-applied source (rotation/flip/straighten/crop) is cached in an `Arc` between
//! frames, which both skips re-running the resample and keeps the GPU source buffer resident.

use super::*;
use crate::edits::LinearOutputNeed;
use std::time::Duration;

/// Long edge of the point-sampled image scopes and HDR telemetry are computed from.
const SCOPE_PROXY_MAX_EDGE: u32 = 1024;
/// Minimum gap between scope refreshes while a slider, curve, crop or speed-edit drag is active.
const DRAG_SCOPE_INTERVAL: Duration = Duration::from_millis(80);

/// The working image a preview renders from.
#[derive(Clone)]
pub(super) enum PreviewSource {
    Working(Arc<DecodedWorking>),
    InteractiveProxy(Arc<LinearImage>),
}

impl PreviewSource {
    fn image(&self) -> &LinearImage {
        match self {
            Self::Working(w) => &w.linear,
            Self::InteractiveProxy(l) => l,
        }
    }

    fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Working(a), Self::Working(b)) => Arc::ptr_eq(a, b),
            (Self::InteractiveProxy(a), Self::InteractiveProxy(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct GeomKey {
    rotation: u8,
    flip_h: bool,
    flip_v: bool,
    straighten: f32,
    crop: Option<CropRect>,
}

impl GeomKey {
    /// Mirrors the conditions in `LinearImage::apply_geometry`.
    fn of(s: &EditSettings, apply_crop: bool) -> Self {
        Self {
            rotation: s.rotation_quarter_turns % 4,
            flip_h: s.flip_horizontal,
            flip_v: s.flip_vertical,
            straighten: if s.straighten_degrees.abs() >= 0.01 { s.straighten_degrees } else { 0.0 },
            crop: (apply_crop && !s.crop.is_full()).then_some(s.crop),
        }
    }

    fn is_identity(&self) -> bool {
        self.rotation == 0 && !self.flip_h && !self.flip_v && self.straighten == 0.0 && self.crop.is_none()
    }
}

/// A rotated/flipped/straightened/cropped copy of a preview source, reused while neither the
/// source nor its geometry changes.
pub(super) struct PreviewGeomCache {
    source: PreviewSource,
    key: GeomKey,
    image: Arc<LinearImage>,
}

/// Apply `settings`' geometry to `source`, reusing `cache` when it matches. Returns `None` when
/// the geometry is the identity (render straight from the source), plus a new cache entry when
/// one had to be built.
fn geometry_applied(
    source: &PreviewSource,
    settings: &EditSettings,
    apply_crop: bool,
    cache: Option<&Arc<PreviewGeomCache>>,
) -> (Option<Arc<LinearImage>>, Option<Arc<PreviewGeomCache>>) {
    let key = GeomKey::of(settings, apply_crop);
    if key.is_identity() {
        return (None, None);
    }
    if let Some(c) = cache
        && c.key == key
        && c.source.same_as(source)
    {
        return (Some(c.image.clone()), None);
    }
    let image = match source.image().apply_geometry(settings, apply_crop) {
        std::borrow::Cow::Owned(img) => Arc::new(img),
        std::borrow::Cow::Borrowed(img) => Arc::new(img.clone()),
    };
    let entry = Arc::new(PreviewGeomCache {
        source: source.clone(),
        key,
        image: image.clone(),
    });
    (Some(image), Some(entry))
}

/// Point-sample a BGRA8 buffer down to at most `max_edge` on its long side (scope input only).
fn decimate_bgra(bgra: &[u8], w: u32, h: u32, max_edge: u32) -> (Vec<u8>, u32, u32) {
    let step = w.max(h).div_ceil(max_edge.max(1)).max(1);
    if step == 1 {
        return (bgra.to_vec(), w, h);
    }
    let (dw, dh) = (w.div_ceil(step), h.div_ceil(step));
    let mut out = Vec::with_capacity((dw * dh * 4) as usize);
    for oy in 0..dh {
        let row = (oy * step) as usize * w as usize;
        for ox in 0..dw {
            let o = (row + (ox * step) as usize) * 4;
            out.extend_from_slice(&bgra[o..o + 4]);
        }
    }
    (out, dw, dh)
}

/// What the scopes are drawn from for one rendered frame.
pub(super) enum ScopeSource {
    Linear(Arc<LinearImage>, f32),
    Bgra(Vec<u8>, u32, u32),
}

/// Everything one Develop preview frame needs, detached from `PhotoApp` so it can render on a
/// background thread.
pub(super) struct PreviewJob {
    path: Option<PathBuf>,
    source: PreviewSource,
    settings: EditSettings,
    /// Geometry-only settings for the left half of the Before/After split wipe, and its position.
    split: Option<(EditSettings, f32)>,
    overlay: Option<(crate::layer_id::LayerId, MaskOverlayStyle)>,
    show_clipping: bool,
    apply_crop: bool,
    hdr_visualize: bool,
    use_linear_pipeline: bool,
    gamut_target: GamutProofTarget,
    linear_need: LinearOutputNeed,
    keep_hdr_linear: bool,
    geom_cache: Option<Arc<PreviewGeomCache>>,
    base_cache: Option<Arc<EditBaseCache>>,
    store_base_cache: bool,
}

pub(super) struct PreviewResult {
    path: Option<PathBuf>,
    width: u32,
    height: u32,
    bgra: Vec<u8>,
    scope: ScopeSource,
    hdr_linear: Option<Arc<LinearImage>>,
    gamut_oob_pct: f32,
    geom_cache: Option<Arc<PreviewGeomCache>>,
    base_cache: Option<Arc<EditBaseCache>>,
    elapsed_ms: f32,
}

impl PreviewJob {
    fn run(self) -> PreviewResult {
        let start = Instant::now();
        let settings = &self.settings;
        let (geom_owned, new_geom_cache) =
            geometry_applied(&self.source, settings, self.apply_crop, self.geom_cache.as_ref());
        let geom: &LinearImage = geom_owned.as_deref().unwrap_or_else(|| self.source.image());

        let mut gamut_oob_pct = 0.0;
        let mut new_base_cache = None;
        let (w, h, mut bgra, linear) = if self.use_linear_pipeline {
            let (w, h, mut bgra, lin) = geom.render_with_linear_output_geometry_applied(
                settings,
                self.overlay,
                self.show_clipping,
                self.apply_crop,
                self.hdr_visualize,
                self.linear_need,
            );
            if self.gamut_target != GamutProofTarget::Off {
                gamut_oob_pct = apply_gamut_soft_proof_bgra(&mut bgra, &lin.pixels, self.gamut_target);
            }
            (w, h, bgra, Some(lin))
        } else {
            // Cached global base pass for painting/anonymizer brush strokes at full working res.
            let mut global_key = settings.clone();
            global_key.layers.clear();
            global_key.redactions.clear();
            let hit = self.base_cache.as_ref().filter(|c| {
                c.path == self.path
                    && c.width == geom.width
                    && c.height == geom.height
                    && c.global_key == global_key
            });
            let mut b = match hit {
                Some(c) => c.bgra.clone(),
                None => {
                    let b = geom.render_base_bgra8_geometry_applied(&global_key);
                    if self.store_base_cache {
                        new_base_cache = Some(Arc::new(EditBaseCache {
                            path: self.path.clone(),
                            global_key,
                            width: geom.width,
                            height: geom.height,
                            bgra: b.clone(),
                        }));
                    }
                    b
                }
            };
            apply_post_layers_bgra_styled(&mut b, geom.width, geom.height, settings, self.overlay);
            (geom.width, geom.height, b, None)
        };

        // Split-screen Before / After wipe (left = original with privacy redactions, right = edited).
        if let Some((geom_only, split_x)) = &self.split {
            let split_geom;
            let orig_src: &LinearImage =
                if GeomKey::of(geom_only, self.apply_crop) == GeomKey::of(settings, self.apply_crop) {
                    geom
                } else {
                    split_geom = geometry_applied(&self.source, geom_only, self.apply_crop, None).0;
                    split_geom.as_deref().unwrap_or_else(|| self.source.image())
                };
            let (bw, bh, orig_bgra) =
                orig_src.render_bgra8_full_options_geometry_applied(geom_only, None, false, self.apply_crop);
            if bw == w && bh == h && orig_bgra.len() == bgra.len() && w > 0 {
                let split_col = (split_x.clamp(0.05, 0.95) * w as f32).round() as usize;
                let stride = w as usize * 4;
                for y in 0..h as usize {
                    let row = y * stride;
                    let copy_bytes = (split_col * 4).min(stride);
                    bgra[row..row + copy_bytes].copy_from_slice(&orig_bgra[row..row + copy_bytes]);
                    // Crisp 2px white divider line
                    for dx in 0..2 {
                        let lx = (split_col + dx).min(w as usize - 1);
                        let o = row + lx * 4;
                        bgra[o] = 240;
                        bgra[o + 1] = 240;
                        bgra[o + 2] = 240;
                    }
                }
            }
        }

        let headroom = settings.hdr_headroom_stops;
        let (scope, hdr_linear) = match linear {
            Some(lin) => {
                let lin = Arc::new(lin);
                let hdr = self.keep_hdr_linear.then(|| lin.clone());
                (ScopeSource::Linear(lin, headroom), hdr)
            }
            None => {
                let (sb, sw, sh) = decimate_bgra(&bgra, w, h, SCOPE_PROXY_MAX_EDGE);
                (ScopeSource::Bgra(sb, sw, sh), None)
            }
        };

        PreviewResult {
            path: self.path,
            width: w,
            height: h,
            bgra,
            scope,
            hdr_linear,
            gamut_oob_pct,
            geom_cache: new_geom_cache,
            base_cache: new_base_cache,
            elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
        }
    }
}

impl PhotoApp {
    /// True while the user is dragging a Develop slider, tone curve point, crop handle or
    /// speed-edit value.
    pub(super) fn develop_interactive_drag(&self) -> bool {
        self.active_drag.is_some()
            || self.tone_curve_drag.is_some()
            || self.crop_drag_kind.is_some()
            || self.speed_edit_drag.is_some()
    }

    /// Re-render the Develop preview for the current edits. Renders off the UI thread; while a
    /// render is in flight, further requests coalesce into one follow-up render of the latest state.
    pub(super) fn reprocess_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.working.is_none() {
            return;
        }
        if self.preview_render_in_flight {
            self.preview_render_pending = true;
            return;
        }
        let Some(job) = self.build_preview_job() else {
            return;
        };
        self.preview_render_in_flight = true;
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { job.run() }).await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.preview_render_in_flight = false;
                app.apply_preview_result(result, window, cx);
                if std::mem::take(&mut app.preview_render_pending) {
                    app.reprocess_preview(window, cx);
                }
            });
        })
        .detach();
    }

    fn build_preview_job(&self) -> Option<PreviewJob> {
        let working = self.working.as_ref()?;
        let cur_raw = self.current_edits();
        let transient_original = self.show_before || self.hold_show_original_uncropped;
        let settings = if transient_original {
            cur_raw.with_only_redactions_uncropped()
        } else if self.hold_mute_edits {
            cur_raw.with_edits_muted_keeping_crop_and_redactions()
        } else if let Some(muted) = self.layer_muted_preview_settings(&cur_raw) {
            muted
        } else {
            cur_raw.with_muted_sections(&self.develop_muted_sections)
        };

        let overlay_id = if transient_original || self.hold_mute_edits || self.structure.develop.layer_mute.is_some() {
            None
        } else if let Some(lid) = self.selected_layer_id {
            let needs_auto_highlight = settings
                .layers
                .iter()
                .find(|l| l.id == lid)
                .is_some_and(|l| !l.has_visible_effect());
            (self.show_mask_overlay || needs_auto_highlight).then_some(lid)
        } else {
            None
        };

        // When interactively adjusting crop or holding M ("Before"), show uncropped frame!
        let apply_crop = !self.show_crop_panel && !transient_original;
        // During drags, keep full working resolution for per-pixel tone/color adjustments and
        // only step down to the 1800px interactive proxy when expensive multi-pass spatial
        // filters or mask layers are active.
        let interactive_drag = self.develop_interactive_drag();
        let has_heavy_spatial_filters = settings.luma_noise_reduction > 0.5
            || settings.chroma_noise_reduction > 0.5
            || settings.clarity.abs() > 0.5
            || settings.dehaze.abs() > 0.5
            || settings.halation > 0.5
            || settings.bloom > 0.5
            || settings.edge_blur > 0.5
            || settings.sharpness > 0.5
            || !settings.layers.is_empty();
        let source = match &self.working_proxy_interactive {
            Some(proxy) if interactive_drag && has_heavy_spatial_filters => {
                PreviewSource::InteractiveProxy(proxy.clone())
            }
            _ => PreviewSource::Working(working.clone()),
        };

        let has_linear_mask_tonal = settings
            .layers
            .iter()
            .any(|l| l.enabled && l.has_tonal_adjustments());
        // Drags render through the same pipeline as the settled preview, so releasing a slider
        // never changes the look; both run on the GPU when an adapter is available.
        let use_linear_pipeline = settings.hdr_enabled
            || self.scope_scale != ScopeScale::Sdr
            || has_linear_mask_tonal
            || !apply_crop
            || self.show_clipping_overlay
            || self.gamut_proof_target != GamutProofTarget::Off;
        let gamut_target = if self.show_before {
            GamutProofTarget::Off
        } else {
            self.gamut_proof_target
        };
        let keep_hdr_linear = settings.hdr_enabled && !self.show_before;
        // Full-resolution linear data is only needed for EDR presentation and gamut proofing;
        // scopes and telemetry read a small proxy.
        let linear_need = if keep_hdr_linear || gamut_target != GamutProofTarget::Off {
            LinearOutputNeed::Full
        } else {
            LinearOutputNeed::ScopeProxy(SCOPE_PROXY_MAX_EDGE)
        };

        let split = (self.show_before_split && !self.show_before).then(|| {
            let mut geom_only = cur_raw.with_edits_muted_keeping_crop_and_redactions();
            if !apply_crop {
                geom_only.crop = CropRect::default();
            }
            (geom_only, self.before_split_x)
        });

        Some(PreviewJob {
            path: self.editing_path.clone(),
            source,
            overlay: overlay_id.map(|id| (id, self.mask_overlay_style)),
            show_clipping: self.show_clipping_overlay && !self.show_before,
            apply_crop,
            hdr_visualize: self.hdr_visualize_headroom && !self.show_before,
            use_linear_pipeline,
            gamut_target,
            linear_need,
            keep_hdr_linear,
            geom_cache: self.preview_geom_cache.clone(),
            base_cache: self.edit_base_cache.clone(),
            // Slider drags change the global key every frame; caching would only add a copy.
            store_base_cache: !interactive_drag,
            split,
            settings,
        })
    }

    fn apply_preview_result(&mut self, r: PreviewResult, window: &mut Window, cx: &mut Context<Self>) {
        // Drop frames for a photo that is no longer open in Develop (or after leaving Develop,
        // where `rendered_preview` belongs to the Loupe).
        if self.mode != ViewMode::Edit || self.working.is_none() || self.editing_path != r.path {
            return;
        }
        if let Some(g) = r.geom_cache {
            self.preview_geom_cache = Some(g);
        }
        if let Some(b) = r.base_cache {
            self.edit_base_cache = Some(b);
        }
        self.gamut_oob_pct = r.gamut_oob_pct;
        self.rendered_hdr_linear = r.hdr_linear;
        self.present_develop_scope(r.scope, window, cx);
        if let Some(render_img) = bgra8_to_render_image(r.width, r.height, r.bgra)
            && let Some(old) = self.rendered_preview.replace(Arc::new(render_img))
        {
            let _ = window.drop_image(old);
        }
        self.last_edit_ms = r.elapsed_ms;
        cx.notify();
    }

    /// Update scopes from a rendered frame, at most every `DRAG_SCOPE_INTERVAL` during drags.
    /// A frame skipped by the throttle is shown when the interval elapses, so scopes never stay
    /// stale after the pointer stops.
    fn present_develop_scope(&mut self, scope: ScopeSource, window: &mut Window, cx: &mut Context<Self>) {
        let throttled = self.develop_interactive_drag()
            && self
                .last_develop_scope_update
                .is_some_and(|t| t.elapsed() < DRAG_SCOPE_INTERVAL);
        if !throttled {
            self.deferred_develop_scope = None;
            self.update_develop_scope_from(scope, window);
            return;
        }
        let timer_running = self.deferred_develop_scope.replace(scope).is_some();
        if timer_running {
            return;
        }
        let wait = self
            .last_develop_scope_update
            .map(|t| DRAG_SCOPE_INTERVAL.saturating_sub(t.elapsed()))
            .unwrap_or(DRAG_SCOPE_INTERVAL);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |app, window, cx| {
                if let Some(scope) = app.deferred_develop_scope.take()
                    && app.mode == ViewMode::Edit
                {
                    app.update_develop_scope_from(scope, window);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn update_develop_scope_from(&mut self, scope: ScopeSource, window: &mut Window) {
        self.last_develop_scope_update = Some(Instant::now());
        match scope {
            ScopeSource::Linear(lin, headroom) => self.update_scope_image_from_linear(&lin, headroom, window),
            ScopeSource::Bgra(bgra, w, h) => self.update_scope_image_owned(bgra, w, h, window),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32) -> LinearImage {
        let pixels = (0..w * h * 3).map(|i| (i % 97) as f32 / 97.0).collect();
        LinearImage::new(w, h, pixels)
    }

    #[test]
    fn geometry_cache_reuses_until_source_or_geometry_changes() {
        let src = PreviewSource::InteractiveProxy(Arc::new(image(40, 30)));
        let identity = EditSettings::default();
        assert!(matches!(geometry_applied(&src, &identity, true, None), (None, None)));

        let rotated = EditSettings { rotation_quarter_turns: 1, ..EditSettings::default() };
        let (img, cache) = geometry_applied(&src, &rotated, true, None);
        let (img, cache) = (img.unwrap(), cache.unwrap());
        assert_eq!((img.width, img.height), (30, 40));

        // Same source + geometry (other edits differ): cache hit, same Arc, so the GPU keeps
        // its resident source buffer.
        let rotated_brighter = EditSettings { exposure: 1.0, ..rotated.clone() };
        let (hit, none) = geometry_applied(&src, &rotated_brighter, true, Some(&cache));
        assert!(none.is_none());
        assert!(Arc::ptr_eq(&hit.unwrap(), &img));

        // Crop only counts when applied.
        let cropped = EditSettings {
            crop: CropRect { x: 0.1, y: 0.1, w: 0.5, h: 0.5 },
            ..rotated.clone()
        };
        let (_, uncropped_entry) = geometry_applied(&src, &cropped, false, Some(&cache));
        assert!(uncropped_entry.is_none());
        let (_, cropped_entry) = geometry_applied(&src, &cropped, true, Some(&cache));
        assert!(cropped_entry.is_some());

        // A different source never reuses the cache.
        let other = PreviewSource::InteractiveProxy(Arc::new(image(40, 30)));
        let (_, rebuilt) = geometry_applied(&other, &rotated, true, Some(&cache));
        assert!(rebuilt.is_some());
    }

    #[test]
    fn bgra_decimation_bounds_long_edge() {
        let (w, h) = (2560u32, 1707u32);
        let bgra = vec![7u8; (w * h * 4) as usize];
        let (out, dw, dh) = decimate_bgra(&bgra, w, h, SCOPE_PROXY_MAX_EDGE);
        assert!(dw <= SCOPE_PROXY_MAX_EDGE && dh <= SCOPE_PROXY_MAX_EDGE);
        assert_eq!(out.len(), (dw * dh * 4) as usize);
        let (same, sw, sh) = decimate_bgra(&bgra[..64], 4, 4, 1024);
        assert_eq!((same.len(), sw, sh), (64, 4, 4));
    }
}
