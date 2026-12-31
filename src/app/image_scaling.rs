//! Nearest-neighbour magnification for Full Screen and the Develop preview, after SwiftUI's
//! `ImageScalingController`: one persisted switch (`imageScalingNearestNeighbor`, default
//! off) shown as View ▸ Image Scaling ▸ Nearest-Neighbor Scaling and toggled by ⌥S in Full
//! Screen, where the HUD reads "Scaling: Nearest Neighbour" or "Scaling: Bilinear".
//!
//! GPUI always samples images linearly, so a magnified photo can't simply switch filters.
//! Instead, while the photo is shown past 100 % (more than one screen pixel per image pixel),
//! the visible crop is upscaled on the CPU with nearest-neighbour to screen resolution and
//! drawn 1:1 over the linear image. The upscale runs on the background executor and is cached
//! per view state; until it is ready the linear image shows, so panning is never slower.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use gpui::{App, Bounds, Corners, EntityId, ImageId, IntoElement, Pixels, RenderImage, Styled, Window, canvas, point, px, size};
use rayon::prelude::*;

/// SwiftUI `UserDefaultsKeys.imageScalingNearestNeighbor`.
pub(crate) const NEAREST_NEIGHBOR_KEY: &str = "imageScalingNearestNeighbor";

/// Upscales larger than this many output pixels fall back to linear scaling.
const MAX_OUTPUT_PIXELS: u64 = 48_000_000;

fn flag() -> &'static AtomicBool {
    static FLAG: OnceLock<AtomicBool> = OnceLock::new();
    FLAG.get_or_init(|| {
        let stored = if cfg!(test) {
            false
        } else {
            crate::swift_defaults::shared().bool(NEAREST_NEIGHBOR_KEY).unwrap_or(false)
        };
        AtomicBool::new(stored)
    })
}

/// Whether magnified photos use nearest-neighbour scaling.
pub(crate) fn nearest_neighbor_enabled() -> bool {
    flag().load(Ordering::Relaxed)
}

/// Sets and persists the scaling filter, then refreshes the View menu's check mark.
pub(crate) fn set_nearest_neighbor(enabled: bool, cx: &mut App) {
    flag().store(enabled, Ordering::Relaxed);
    if !cfg!(test) {
        let _ = crate::swift_defaults::shared().set_bool(NEAREST_NEIGHBOR_KEY, enabled);
    }
    crate::menus::refresh(cx);
}

/// SwiftUI `ImageScalingController.toggle()`.
pub(crate) fn toggle_nearest_neighbor(cx: &mut App) {
    set_nearest_neighbor(!nearest_neighbor_enabled(), cx);
}

/// The Full Screen HUD label.
pub(crate) fn scaling_label() -> &'static str {
    if nearest_neighbor_enabled() { tr!("Scaling: Nearest Neighbour") } else { tr!("Scaling: Bilinear") }
}

/// Source crop and output size of one upscale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NearestKey {
    image: ImageId,
    /// Source pixels `x0, y0, x1, y1` (exclusive ends).
    rect: (u32, u32, u32, u32),
    /// Output pixels.
    out: (u32, u32),
}

#[derive(Default)]
pub(crate) struct NearestCache {
    ready: Option<(NearestKey, Arc<RenderImage>)>,
    in_flight: Option<NearestKey>,
    queued: Option<(NearestKey, Arc<RenderImage>)>,
}

thread_local! {
    static CACHES: RefCell<Vec<(&'static str, Rc<RefCell<NearestCache>>)>> = const { RefCell::new(Vec::new()) };
}

fn cache_for(surface: &'static str) -> Rc<RefCell<NearestCache>> {
    CACHES.with(|caches| {
        let mut caches = caches.borrow_mut();
        if let Some((_, c)) = caches.iter().find(|(s, _)| *s == surface) {
            return c.clone();
        }
        let c = Rc::new(RefCell::new(NearestCache::default()));
        caches.push((surface, c.clone()));
        c
    })
}

/// Nearest-neighbour upscale of `rect` from a 4-byte-per-pixel image to `out_w × out_h`.
pub(crate) fn nearest_crop(
    src: &[u8],
    src_w: u32,
    rect: (u32, u32, u32, u32),
    out_w: u32,
    out_h: u32,
) -> Vec<u8> {
    let (x0, y0, x1, y1) = rect;
    let (cw, ch) = ((x1 - x0) as u64, (y1 - y0) as u64);
    let stride = src_w as usize * 4;
    let xs: Vec<usize> = (0..out_w as u64)
        .map(|x| (x0 as u64 + (x * cw / out_w as u64).min(cw - 1)) as usize * 4)
        .collect();
    let mut out = vec![0u8; out_w as usize * out_h as usize * 4];
    out.par_chunks_mut(out_w as usize * 4).enumerate().for_each(|(y, row)| {
        let sy = y0 as u64 + (y as u64 * ch / out_h as u64).min(ch - 1);
        let line = &src[sy as usize * stride..sy as usize * stride + stride];
        for (px, &sx) in row.chunks_exact_mut(4).zip(&xs) {
            px.copy_from_slice(&line[sx..sx + 4]);
        }
    });
    out
}

/// Where the image sits in `container` with object-fit: contain.
fn contain(container: Bounds<Pixels>, src_w: f32, src_h: f32) -> (f32, f32, f32) {
    let (bx, by) = (f32::from(container.origin.x), f32::from(container.origin.y));
    let (bw, bh) = (f32::from(container.size.width), f32::from(container.size.height));
    let scale = (bw / src_w).min(bh / src_h);
    (bx + (bw - src_w * scale) / 2.0, by + (bh - src_h * scale) / 2.0, scale)
}

/// The visible source crop for an image fitted into `container` and clipped to `clip`, as
/// (key rect, output size, destination bounds), when the image is magnified past 100 %.
pub(crate) fn plan(
    container: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    src_w: u32,
    src_h: u32,
    scale_factor: f32,
) -> Option<((u32, u32, u32, u32), (u32, u32), Bounds<Pixels>)> {
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let (sw, sh) = (src_w as f32, src_h as f32);
    let (ix, iy, scale) = contain(container, sw, sh);
    if !(scale * scale_factor > 1.0 + 1e-3) || !scale.is_finite() {
        return None;
    }
    let image = Bounds::new(point(px(ix), px(iy)), size(px(sw * scale), px(sh * scale)));
    let vis = image.intersect(&clip);
    let (vx, vy) = (f32::from(vis.origin.x), f32::from(vis.origin.y));
    let (vw, vh) = (f32::from(vis.size.width), f32::from(vis.size.height));
    if vw <= 0.0 || vh <= 0.0 {
        return None;
    }
    let x0 = ((vx - ix) / scale).floor().clamp(0.0, sw - 1.0) as u32;
    let y0 = ((vy - iy) / scale).floor().clamp(0.0, sh - 1.0) as u32;
    let x1 = ((vx + vw - ix) / scale).ceil().clamp(x0 as f32 + 1.0, sw) as u32;
    let y1 = ((vy + vh - iy) / scale).ceil().clamp(y0 as f32 + 1.0, sh) as u32;
    let dest = Bounds::new(
        point(px(ix + x0 as f32 * scale), px(iy + y0 as f32 * scale)),
        size(px((x1 - x0) as f32 * scale), px((y1 - y0) as f32 * scale)),
    );
    let out_w = (f32::from(dest.size.width) * scale_factor).round().max(1.0) as u32;
    let out_h = (f32::from(dest.size.height) * scale_factor).round().max(1.0) as u32;
    if u64::from(out_w) * u64::from(out_h) > MAX_OUTPUT_PIXELS {
        return None;
    }
    Some(((x0, y0, x1, y1), (out_w, out_h), dest))
}

/// Where an earlier crop belongs now, if it was built for the same image at the same
/// magnification. `rect` / `dest` are the current crop and its on-screen bounds.
fn restaged(old: &NearestKey, new: &NearestKey, rect: (u32, u32, u32, u32), dest: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    if old.image != new.image {
        return None;
    }
    let ratio = |k: &NearestKey| k.out.0 as f32 / (k.rect.2 - k.rect.0) as f32;
    if (ratio(old) - ratio(new)).abs() > 0.01 * ratio(new) {
        return None;
    }
    // Screen points per source pixel, from the current crop.
    let per_px = f32::from(dest.size.width) / (rect.2 - rect.0) as f32;
    let x = f32::from(dest.origin.x) + (old.rect.0 as f32 - rect.0 as f32) * per_px;
    let y = f32::from(dest.origin.y) + (old.rect.1 as f32 - rect.1 as f32) * per_px;
    Some(Bounds::new(
        point(px(x), px(y)),
        size(px((old.rect.2 - old.rect.0) as f32 * per_px), px((old.rect.3 - old.rect.1) as f32 * per_px)),
    ))
}

fn start(cache: Rc<RefCell<NearestCache>>, key: NearestKey, src: Arc<RenderImage>, view: EntityId, cx: &mut App) {
    cache.borrow_mut().in_flight = Some(key);
    let job = cx.background_executor().spawn(async move {
        let src_w = src.size(0).width.0.max(0) as u32;
        let bytes = src.as_bytes(0)?;
        let out = nearest_crop(bytes, src_w, key.rect, key.out.0, key.out.1);
        crate::decoder::bgra8_to_render_image(key.out.0, key.out.1, out).map(Arc::new)
    });
    cx.spawn(async move |cx| {
        let image = job.await;
        cx.update(|cx| {
            let next = {
                let mut c = cache.borrow_mut();
                c.in_flight = None;
                if let Some(image) = image {
                    c.ready = Some((key, image));
                }
                c.queued.take()
            };
            if let Some((next_key, next_src)) = next {
                start(cache.clone(), next_key, next_src, view, cx);
            }
            cx.notify(view);
        });
    })
    .detach();
}

/// Paints the nearest-neighbour crop of `src` over its linear rendering in `container`, or
/// asks for it to be built.
fn paint(
    surface: &'static str,
    src: &Arc<RenderImage>,
    container: Bounds<Pixels>,
    view: EntityId,
    window: &mut Window,
    cx: &mut App,
) {
    let frame = src.size(0);
    let clip = window.content_mask().bounds;
    let Some((rect, out, dest)) =
        plan(container, clip, frame.width.0.max(0) as u32, frame.height.0.max(0) as u32, window.scale_factor())
    else {
        return;
    };
    let key = NearestKey { image: src.id, rect, out };
    let cache = cache_for(surface);
    let ready = cache.borrow().ready.clone();
    if let Some((ready_key, image)) = ready {
        if ready_key == key {
            let _ = window.paint_image(dest, dest, Corners::default(), image, 0, false);
            return;
        }
        // While a pan's new crop is built, keep the previous one in place at the same
        // magnification so the photo doesn't flash soft.
        if let Some(stale) = restaged(&ready_key, &key, rect, dest) {
            let _ = window.paint_image(stale, stale, Corners::default(), image, 0, false);
        }
    }
    let busy = {
        let mut c = cache.borrow_mut();
        if c.in_flight == Some(key) {
            return;
        }
        if c.in_flight.is_some() {
            c.queued = Some((key, src.clone()));
            true
        } else {
            false
        }
    };
    if !busy {
        start(cache, key, src.clone(), view, cx);
    }
}

/// An overlay for a magnified image's container: draws the nearest-neighbour rendition when
/// the switch is on. `None` when it is off.
pub(crate) fn nearest_overlay(
    surface: &'static str,
    src: Arc<RenderImage>,
    view: EntityId,
) -> Option<impl IntoElement> {
    nearest_neighbor_enabled().then(|| {
        canvas(|_, _, _| {}, move |bounds, _, window, cx| paint(surface, &src, bounds, view, window, cx))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn nearest_crop_duplicates_pixels() {
        // 2×1 image: red, blue (BGRA).
        let src = [0, 0, 255, 255, 255, 0, 0, 255];
        let out = nearest_crop(&src, 2, (0, 0, 2, 1), 4, 2);
        assert_eq!(out.len(), 4 * 2 * 4);
        let px = |i: usize| &out[i * 4..i * 4 + 4];
        assert_eq!(px(0), &src[0..4]);
        assert_eq!(px(1), &src[0..4]);
        assert_eq!(px(2), &src[4..8]);
        assert_eq!(px(3), &src[4..8]);
        assert_eq!(px(4), &src[0..4]);
        assert_eq!(px(7), &src[4..8]);
    }

    #[test]
    fn plan_only_when_magnified() {
        // 1000 px image in a 500 pt box on a 1× screen: minified.
        assert!(plan(b(0.0, 0.0, 500.0, 500.0), b(0.0, 0.0, 500.0, 500.0), 1000, 1000, 1.0).is_none());
        // Same box on a 2× screen: exactly 1:1, still not magnified.
        assert!(plan(b(0.0, 0.0, 500.0, 500.0), b(0.0, 0.0, 500.0, 500.0), 1000, 1000, 2.0).is_none());
        // Zoomed 4× and clipped to a 500 pt viewport: only the visible quarter is upscaled.
        let (rect, out, dest) =
            plan(b(-750.0, -750.0, 2000.0, 2000.0), b(0.0, 0.0, 500.0, 500.0), 1000, 1000, 2.0).unwrap();
        assert_eq!(rect, (375, 375, 625, 625));
        assert_eq!(out, (1000, 1000));
        assert_eq!(f32::from(dest.origin.x), 0.0);
        assert_eq!(f32::from(dest.size.width), 500.0);
    }

    #[test]
    fn plan_uses_contain_fit() {
        // A 2:1 image in a square box is letterboxed vertically.
        let (rect, _, dest) = plan(b(0.0, 0.0, 400.0, 400.0), b(0.0, 0.0, 400.0, 400.0), 100, 50, 1.0).unwrap();
        assert_eq!(rect, (0, 0, 100, 50));
        assert_eq!(f32::from(dest.origin.y), 100.0);
        assert_eq!(f32::from(dest.size.height), 200.0);
    }

    #[test]
    fn stale_crop_follows_the_pan() {
        let id = ImageId(1);
        let old = NearestKey { image: id, rect: (100, 100, 200, 200), out: (400, 400) };
        let new = NearestKey { image: id, rect: (110, 100, 210, 200), out: (400, 400) };
        // The current crop starts at x = 110 and is drawn at the origin, 2 pt per pixel.
        let dest = b(0.0, 0.0, 200.0, 200.0);
        let stale = restaged(&old, &new, new.rect, dest).unwrap();
        assert_eq!(f32::from(stale.origin.x), -20.0);
        assert_eq!(f32::from(stale.size.width), 200.0);
        // A different zoom isn't reused.
        let zoomed = NearestKey { out: (800, 800), ..new };
        assert!(restaged(&old, &zoomed, new.rect, dest).is_none());
    }

    #[test]
    fn hud_label_matches_swiftui() {
        assert_eq!(scaling_label(), "Scaling: Bilinear");
    }
}
