//! Mask coverage with SwiftUI's semantics (`EditAdjustmentsShared.h`, `EditAdjustments.metal`).
//!
//! - Radial / rectangle: a rotated rounded-rectangle gauge in aspect-corrected space with
//!   SwiftUI's Gaussian feather (10 % coverage at the drawn outline, no hard cutoff).
//! - Linear gradient: 100 % at the start point, 0 % at the end, smoothstep across.
//! - Brush: per stroke a max (or, for soft uniform-flow strokes, smooth odds-sum) envelope of
//!   SwiftUI's dab profile, strokes composited source-over / multiplicatively erased.
//! - Luminance range: SwiftUI's asymmetric low/high feather gate on perceptual luma.
//!
//! Rasterized masks are cached by geometry and size so repainting Develop doesn't
//! re-rasterize unchanged masks.

use crate::edits::{BrushDab, MaskLayer};
use rayon::prelude::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `analyticFeatherCoverage`.
pub fn feather_coverage(dist: f32, feather: f32) -> f32 {
    let f = feather.clamp(0.0, 1.0);
    if f <= 0.0 {
        return if dist <= 1.0 { 1.0 } else { 0.0 };
    }
    let inner = 1.0 - f;
    if dist <= inner {
        return 1.0;
    }
    let t = (dist - inner) / f;
    (-3.321_928_1 * t * t).exp2()
}

/// `roundedRectangleGauge`: 1.0 on the outline of a rounded rectangle whose corners have
/// radius `radius` (0 = sharp, 1 = ellipse) in the unit square.
pub fn rounded_rectangle_gauge(px: f32, py: f32, radius: f32) -> f32 {
    let r = radius.clamp(0.0, 1.0);
    let straight = 1.0 - r;
    let (ax, ay) = (px.abs(), py.abs());
    let major = ax.max(ay);
    let minor = ax.min(ay);
    if minor <= straight * major {
        return major;
    }
    let radial = (ax * ax + ay * ay).sqrt();
    let (dx, dy) = (ax / radial.max(1e-7), ay / radial.max(1e-7));
    let sum = dx + dy;
    let disc = straight * straight * sum * sum - (2.0 * straight * straight - r * r);
    let boundary = straight * sum + disc.max(0.0).sqrt();
    radial / boundary.max(1e-7)
}

/// Coverage of a rotated (rounded) ellipse/rectangle. `rx` is the true semi-axis as a
/// fraction of the frame width, `ry` as a fraction of its height, `rotation_deg` clockwise
/// on screen, `feather` 0…1.
#[allow(clippy::too_many_arguments)]
pub fn shape_mask(
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    rotation_deg: f32,
    corner_radius: f32,
    feather: f32,
) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    if w == 0 || h == 0 {
        return out;
    }
    let aspect = w as f32 / h as f32;
    let (s, c) = rotation_deg.to_radians().sin_cos();
    let (a, b) = (rx * aspect, ry);
    if a <= 0.0 || b <= 0.0 {
        return out;
    }
    let (inv_w, inv_h) = (1.0 / w as f32, 1.0 / h as f32);
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let v = (y as f32 + 0.5) * inv_h;
        let dy = v - cy;
        for (x, slot) in row.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) * inv_w;
            let dx = (u - cx) * aspect;
            let lx = dx * c + dy * s;
            let ly = -dx * s + dy * c;
            let dist = rounded_rectangle_gauge(lx / a, ly / b, corner_radius);
            *slot = feather_coverage(dist, feather);
        }
    });
    out
}

/// `linearGradientCoverage`: full at (x0, y0), zero at (x1, y1).
pub fn linear_mask(w: usize, h: usize, x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    if w == 0 || h == 0 {
        return out;
    }
    let aspect = w as f32 / h as f32;
    let (sx, sy) = (x0 * aspect, y0);
    let (dx, dy) = ((x1 - x0) * aspect, y1 - y0);
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-10 {
        return out;
    }
    let (inv_w, inv_h) = (1.0 / w as f32, 1.0 / h as f32);
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let v = (y as f32 + 0.5) * inv_h;
        for (x, slot) in row.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) * inv_w * aspect;
            let t = ((u - sx) * dx + (v - sy) * dy) / len2;
            *slot = 1.0 - smoothstep(0.0, 1.0, t.clamp(0.0, 1.0));
        }
    });
    out
}

const MIN_AA_RADIUS: f32 = 0.5;
const GAUSSIAN_CUTOFF: f32 = 3.45;

fn softness_radius(nominal: f32, hardness: f32) -> f32 {
    nominal * (1.0 - hardness.clamp(0.0, 1.0))
}

fn outer_radius(nominal: f32, hardness: f32) -> f32 {
    let soft = softness_radius(nominal, hardness);
    if soft <= MIN_AA_RADIUS {
        return nominal + MIN_AA_RADIUS;
    }
    nominal - soft + GAUSSIAN_CUTOFF * soft
}

/// SwiftUI's dab falloff (`stampBrush`): 50 % at the nominal radius.
fn dab_falloff(dist: f32, nominal: f32, hardness: f32) -> f32 {
    let soft = softness_radius(nominal, hardness);
    if soft <= MIN_AA_RADIUS {
        return 1.0 - smoothstep(nominal - 0.5, nominal + 0.5, dist);
    }
    let inner = nominal - soft;
    let outer = inner + GAUSSIAN_CUTOFF * soft;
    if dist >= outer {
        return 0.0;
    }
    let t = ((dist - inner) / soft).max(0.0);
    (-t * t).exp2() * (1.0 - smoothstep(2.8, 3.45, t))
}

struct Stroke<'a> {
    dabs: &'a [BrushDab],
}

/// Groups dabs into strokes: consecutive dabs sharing a non-zero `stroke` id. Dabs from older
/// Rust builds (`stroke == 0`) each form their own stroke, so they keep building up.
fn strokes(dabs: &[BrushDab]) -> Vec<Stroke<'_>> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=dabs.len() {
        let boundary = i == dabs.len()
            || dabs[i].stroke == 0
            || dabs[i].stroke != dabs[start].stroke
            || dabs[i].erase != dabs[start].erase;
        if boundary {
            out.push(Stroke { dabs: &dabs[start..i] });
            start = i;
        }
    }
    out
}

fn uses_odds_envelope(stroke: &[BrushDab], radius_px: f32) -> bool {
    let Some(first) = stroke.first() else { return false };
    if softness_radius(radius_px, first.hardness) <= MIN_AA_RADIUS {
        return false;
    }
    stroke[1..].iter().all(|d| {
        (d.flow - first.flow).abs() <= 1e-4 && softness_radius(radius_px, d.hardness) > MIN_AA_RADIUS
    })
}

fn odds_weights(stroke: &[BrushDab], radius_px: f32, w: usize, h: usize) -> Vec<f32> {
    if stroke.len() == 1 {
        return vec![1.0];
    }
    let seg = |a: &BrushDab, b: &BrushDab| {
        let dx = (b.x - a.x) * w as f32;
        let dy = (b.y - a.y) * h as f32;
        let ds = (dx * dx + dy * dy).sqrt();
        if ds <= 0.0 {
            return 0.0;
        }
        let hd = (0.5 * (a.hardness + b.hardness)).clamp(0.0, 1.0);
        let soft = softness_radius(radius_px, hd);
        let norm = ((radius_px * soft).sqrt() * (1.716 - 0.189 * hd)).max(1.0);
        (ds / norm).min(1.0)
    };
    let mut weights = vec![0.0f32; stroke.len()];
    weights[0] += 0.5;
    let n = stroke.len();
    weights[n - 1] += 0.5;
    for i in 1..n {
        let s = seg(&stroke[i - 1], &stroke[i]);
        weights[i - 1] += 0.5 * s;
        weights[i] += 0.5 * s;
    }
    weights
}

/// Rasterizes brush dabs (radius relative to the frame's short side) into `alpha`, on top of
/// what it holds (an AI matte, for AI + brush refinement).
pub fn brush_into(alpha: &mut [f32], w: usize, h: usize, dabs: &[BrushDab]) {
    if w == 0 || h == 0 || dabs.is_empty() {
        return;
    }
    let short = w.min(h) as f32;
    let mut env = vec![0.0f32; w * h];
    for stroke in strokes(dabs) {
        let d = stroke.dabs;
        let radius_px = (d[0].radius * short).max(0.5);
        let density = d[0].density.clamp(0.0, 1.0);
        let erase = d[0].erase;
        // Bounding box of the stroke.
        let (mut bx0, mut by0, mut bx1, mut by1) = (w, h, 0usize, 0usize);
        for dab in d {
            let r = outer_radius(radius_px, dab.hardness);
            let cx = dab.x * w as f32;
            let cy = dab.y * h as f32;
            bx0 = bx0.min(((cx - r).floor().max(0.0)) as usize);
            by0 = by0.min(((cy - r).floor().max(0.0)) as usize);
            bx1 = bx1.max(((cx + r).ceil().max(0.0) as usize).min(w));
            by1 = by1.max(((cy + r).ceil().max(0.0) as usize).min(h));
        }
        if bx0 >= bx1 || by0 >= by1 {
            continue;
        }
        let bw = bx1 - bx0;
        let odds = uses_odds_envelope(d, radius_px);
        let weights = if odds { odds_weights(d, radius_px, w, h) } else { Vec::new() };
        let first_flow = d[0].flow;
        // Build the envelope over the bbox rows in parallel.
        env[by0 * w..by1 * w].par_chunks_mut(w).enumerate().for_each(|(i, row)| {
            let py = (by0 + i) as f32 + 0.5;
            let row = &mut row[bx0..bx1];
            row.fill(0.0);
            for (k, dab) in d.iter().enumerate() {
                let cy = dab.y * h as f32;
                let r = outer_radius(radius_px, dab.hardness);
                if (py - cy).abs() > r {
                    continue;
                }
                let cx = dab.x * w as f32;
                let x0 = ((cx - r).floor().max(bx0 as f32)) as usize;
                let x1 = ((cx + r).ceil().max(0.0) as usize).min(bx1);
                for x in x0..x1 {
                    let dx = x as f32 + 0.5 - cx;
                    let dy = py - cy;
                    let f = dab_falloff((dx * dx + dy * dy).sqrt(), radius_px, dab.hardness);
                    if f <= 0.0 {
                        continue;
                    }
                    let slot = &mut row[x - bx0];
                    if odds {
                        let o = (f / (1.0 - f).max(1e-4)).min(1000.0);
                        *slot = (*slot + weights[k] * o).min(60000.0);
                    } else {
                        *slot = slot.max((f * dab.flow).min(density));
                    }
                }
            }
            if odds {
                for v in row.iter_mut() {
                    if *v > 0.0 {
                        let base = *v / (1.0 + *v);
                        let s = smoothstep(0.92, 0.98, base);
                        let shape = base + (1.0 - base) * s * s;
                        *v = (shape * first_flow).min(density);
                    }
                }
            }
        });
        alpha[by0 * w..by1 * w]
            .par_chunks_mut(w)
            .zip(env[by0 * w..by1 * w].par_chunks(w))
            .for_each(|(arow, erow)| {
                for x in bx0..bx1 {
                    let e = erow[x];
                    if e <= 0.0 {
                        continue;
                    }
                    let a = arow[x];
                    arow[x] = if erase { a * (1.0 - e) } else { a + e * (1.0 - a) };
                }
            });
        let _ = bw;
    }
}

/// SwiftUI's luminance-range gate on perceptual (gamma 2.2) luma.
pub fn swift_lum_gate(p_luma: f32, min: f32, max: f32, feather_low: f32, feather_high: f32) -> f32 {
    let low = if min <= 0.0001 {
        1.0
    } else if feather_low > 1e-5 {
        smoothstep(min - feather_low, min, p_luma)
    } else if p_luma >= min {
        1.0
    } else {
        0.0
    };
    let high = if max >= 0.9999 {
        1.0
    } else if feather_high > 1e-5 {
        1.0 - smoothstep(max, max + feather_high, p_luma)
    } else if p_luma >= max {
        0.0
    } else {
        1.0
    };
    (low * high).clamp(0.0, 1.0)
}

/// Separable Gaussian on a single-channel matte (`radius` in pixels, sigma = radius / 2).
pub fn gaussian_blur_matte(buf: &mut [f32], w: usize, h: usize, radius: f32) {
    let r = radius.ceil() as i32;
    if r < 1 || w < 2 || h < 2 {
        return;
    }
    let sigma = (radius * 0.5).max(0.1);
    let two_s2 = 2.0 * sigma * sigma;
    let weights: Vec<f32> = (-r..=r).map(|i| (-((i * i) as f32) / two_s2).exp()).collect();
    let norm: f32 = weights.iter().sum();
    let mut tmp = vec![0.0f32; w * h];
    tmp.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let mut acc = 0.0;
            for (k, wt) in weights.iter().enumerate() {
                let sx = (x as i32 + k as i32 - r).clamp(0, w as i32 - 1) as usize;
                acc += buf[y * w + sx] * wt;
            }
            *out = acc / norm;
        }
    });
    buf.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let mut acc = 0.0;
            for (k, wt) in weights.iter().enumerate() {
                let sy = (y as i32 + k as i32 - r).clamp(0, h as i32 - 1) as usize;
                acc += tmp[sy * w + x] * wt;
            }
            *out = acc / norm;
        }
    });
}

/// SwiftUI's luminance-matte spatial feather: sigma = long edge × (0.002 f + 0.038 f²),
/// computed on a box-reduced copy for wide sigmas.
pub fn swift_spatial_feather(buf: &mut [f32], w: usize, h: usize, feather: f32) {
    let f = feather.clamp(0.0, 1.0);
    if f <= 0.001 || w < 2 || h < 2 {
        return;
    }
    let sigma = (w.max(h) as f32 * (0.002 * f + 0.038 * f * f)).max(0.35);
    const MAX_DIRECT: f32 = 6.0;
    if sigma <= MAX_DIRECT {
        gaussian_blur_matte(buf, w, h, (sigma * 2.0).max(1.0));
        return;
    }
    let factor = (sigma / MAX_DIRECT).ceil() as usize;
    let (sw, sh) = (w.div_ceil(factor), h.div_ceil(factor));
    let mut small = vec![0.0f32; sw * sh];
    small.par_chunks_mut(sw).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let (x0, y0) = (x * factor, y * factor);
            let (x1, y1) = ((x0 + factor).min(w), (y0 + factor).min(h));
            let mut acc = 0.0;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    acc += buf[yy * w + xx];
                }
            }
            *out = acc / ((x1 - x0) * (y1 - y0)).max(1) as f32;
        }
    });
    let ff = factor as f32;
    let reduced = ((sigma * sigma - ff * ff / 4.0).max(0.25 * ff * ff)).sqrt() / ff;
    gaussian_blur_matte(&mut small, sw, sh, (reduced * 2.0).max(1.0));
    buf.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let sy = ((y as f32 + 0.5) / ff - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = sy - y0 as f32;
        for (x, out) in row.iter_mut().enumerate() {
            let sx = ((x as f32 + 0.5) / ff - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = sx - x0 as f32;
            let a = small[y0 * sw + x0] + (small[y0 * sw + x1] - small[y0 * sw + x0]) * tx;
            let b = small[y1 * sw + x0] + (small[y1 * sw + x1] - small[y1 * sw + x0]) * tx;
            *out = a + (b - a) * ty;
        }
    });
}

// MARK: - Cache

type CacheMap = HashMap<u64, (u64, Arc<Vec<f32>>)>;

fn cache() -> &'static Mutex<(CacheMap, u64)> {
    static CACHE: OnceLock<Mutex<(CacheMap, u64)>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new((HashMap::new(), 0)))
}

/// Total cached floats before the oldest entries are dropped (~256 MB).
const CACHE_BUDGET: usize = 64 * 1024 * 1024;

/// A key over everything that shapes a layer's raw geometry coverage.
pub fn geometry_key(layer: &MaskLayer, w: usize, h: usize, inverted: bool, opacity: f32) -> u64 {
    let mut hs = std::collections::hash_map::DefaultHasher::new();
    (w, h, inverted, opacity.to_bits()).hash(&mut hs);
    std::mem::discriminant(&layer.kind).hash(&mut hs);
    for v in [
        layer.cx,
        layer.cy,
        layer.rx,
        layer.ry,
        layer.rotation,
        layer.feather,
        layer.corner_radius,
        layer.x0,
        layer.y0,
        layer.x1,
        layer.y1,
        layer.ai_black_point,
        layer.ai_white_point,
        layer.ai_blur_radius,
    ] {
        v.to_bits().hash(&mut hs);
    }
    for d in &layer.dabs {
        (
            d.x.to_bits(),
            d.y.to_bits(),
            d.radius.to_bits(),
            d.hardness.to_bits(),
            d.flow.to_bits(),
            d.density.to_bits(),
            d.erase,
            d.stroke,
        )
            .hash(&mut hs);
    }
    if let Some(ai) = &layer.ai_mask {
        (ai.width, ai.height).hash(&mut hs);
        ai.alpha_u8.hash(&mut hs);
    }
    hs.finish()
}

/// Returns the cached coverage for `key`, or computes and stores it.
pub fn cached(key: u64, compute: impl FnOnce() -> Vec<f32>) -> Arc<Vec<f32>> {
    if let Ok(mut guard) = cache().lock() {
        let (map, clock) = &mut *guard;
        *clock += 1;
        let now = *clock;
        if let Some((stamp, v)) = map.get_mut(&key) {
            *stamp = now;
            return v.clone();
        }
    }
    let value = Arc::new(compute());
    if let Ok(mut guard) = cache().lock() {
        let (map, clock) = &mut *guard;
        let mut total: usize = map.values().map(|(_, v)| v.len()).sum::<usize>() + value.len();
        while total > CACHE_BUDGET && !map.is_empty() {
            let oldest = map.iter().min_by_key(|(_, (s, _))| *s).map(|(k, _)| *k);
            if let Some(k) = oldest
                && let Some((_, v)) = map.remove(&k)
            {
                total -= v.len();
            } else {
                break;
            }
        }
        map.insert(key, (*clock, value.clone()));
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feather_is_ten_percent_at_outline() {
        assert!((feather_coverage(1.0, 0.5) - 0.1).abs() < 1e-4);
        assert_eq!(feather_coverage(0.4, 0.5), 1.0);
        assert_eq!(feather_coverage(1.2, 0.0), 0.0);
    }

    #[test]
    fn gauge_is_ellipse_at_full_radius_and_box_at_zero() {
        assert!((rounded_rectangle_gauge(0.6, 0.8, 1.0) - 1.0).abs() < 1e-5);
        assert!((rounded_rectangle_gauge(0.9, 0.9, 0.0) - 0.9).abs() < 1e-6);
    }

    #[test]
    fn rotated_ellipse_follows_its_angle() {
        // A long thin ellipse rotated 90°: tall instead of wide.
        let (w, h) = (64, 64);
        let m = shape_mask(w, h, 0.5, 0.5, 0.4, 0.05, 90.0, 1.0, 0.0);
        assert_eq!(m[(32 - 20) * w + 32], 1.0);
        assert_eq!(m[32 * w + 32 + 20], 0.0);
    }

    #[test]
    fn brush_stroke_caps_at_flow_and_strokes_accumulate() {
        let (w, h) = (64, 64);
        let dab = |x: f32, stroke: u32| BrushDab {
            x,
            y: 0.5,
            radius: 0.1,
            hardness: 1.0,
            flow: 0.5,
            erase: false,
            stroke,
            density: 1.0,
        };
        let mut a = vec![0.0; w * h];
        brush_into(&mut a, w, h, &[dab(0.5, 1), dab(0.51, 1)]);
        assert!((a[32 * w + 32] - 0.5).abs() < 1e-3, "one stroke caps at flow");
        brush_into(&mut a, w, h, &[dab(0.5, 2)]);
        assert!((a[32 * w + 32] - 0.75).abs() < 1e-3, "a second stroke builds up");
    }
}
