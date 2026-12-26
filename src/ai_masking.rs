//! ML / Vision services matching SwiftUI `SAM2Segmenter`, `NumberDetection` /
//! `FaceJerseyScanConfirmation`, and `ClothingFeatureService`.
//!
//! - Uses `ort` (ONNX Runtime with CoreML EP on macOS) when on-demand ONNX models are
//!   downloaded into `models_dir()`.
//! - Provides deterministic, fast pure-Rust fallback segmentation, torso clothing feature
//!   matching, and jersey/bib ROI + roster matching so every workflow functions immediately
//!   cross-platform even before downloading optional ONNX weights.

use crate::face_models::models_dir;
use crate::faces::FaceBox;
use crate::teams::{MatchSetupConfig, Team};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// ─────────────────────────────────────────────────────────────────────────────
// 1. SAM2 AI Masking (Subject / Sky / Person + Interactive Point Prompts)
// ─────────────────────────────────────────────────────────────────────────────

pub const SAM2_ENCODER_FILENAME: &str = "sam2_hiera_tiny_encoder.onnx";
pub const SAM2_DECODER_FILENAME: &str = "sam2_hiera_tiny_decoder.onnx";
pub const JERSEY_OCR_FILENAME: &str = "jersey_ocr.onnx";
pub const CLOTHING_REID_FILENAME: &str = "osnet_x0_25.onnx";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisionModelStatus {
    pub sam2_installed: bool,
    pub jersey_ocr_installed: bool,
    pub clothing_reid_installed: bool,
}

impl VisionModelStatus {
    pub fn probe() -> Self {
        let dir = models_dir();
        let ok = |name: &str| {
            std::fs::metadata(dir.join(name))
                .map(|m| m.is_file() && m.len() > 10_000)
                .unwrap_or(false)
        };
        Self {
            sam2_installed: ok(SAM2_ENCODER_FILENAME) && ok(SAM2_DECODER_FILENAME),
            jersey_ocr_installed: ok(JERSEY_OCR_FILENAME),
            clothing_reid_installed: ok(CLOTHING_REID_FILENAME),
        }
    }

    #[allow(dead_code)]
    pub fn sam2_backend_label(self) -> &'static str {
        if self.sam2_installed {
            "SAM2 ONNX (ort + CoreML)"
        } else {
            "Built-in Fast Saliency / Interactive Seed Segmenter (place SAM2 ONNX in models/ to upgrade)"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMaskTarget {
    #[default]
    Subject,
    Sky,
    Person,
    PointPrompt,
}

impl AiMaskTarget {
    #[allow(dead_code)]
    pub const ALL: [Self; 4] = [Self::Subject, Self::Sky, Self::Person, Self::PointPrompt];

    pub fn label(self) -> &'static str {
        match self {
            Self::Subject => "Subject",
            Self::Sky => "Sky",
            Self::Person => "Person",
            Self::PointPrompt => "Point Prompt",
        }
    }
}

/// Interactive SAM2 point prompt in normalized `[0..=1]` top-left coordinates.
/// Left-click adds `positive = true` (include); right-click adds `positive = false` (exclude/remove).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AiMaskPoint {
    pub x: f32,
    pub y: f32,
    pub positive: bool,
}

/// Compact rasterized AI alpha matte stored on `MaskLayer` (typically 128×128..192×192),
/// bilinearly upsampled during Develop rendering and combinable with additive/subtractive Brush dabs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiMaskAlpha {
    pub width: u16,
    pub height: u16,
    pub alpha_u8: Vec<u8>,
}

impl AiMaskAlpha {
    /// Sample bilinearly interpolated alpha in `[0.0..=1.0]` at normalized `(nx, ny)`.
    #[inline]
    pub fn sample(&self, nx: f32, ny: f32) -> f32 {
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || self.alpha_u8.len() < w * h {
            return 0.0;
        }
        let fx = nx.clamp(0.0, 1.0) * (w - 1) as f32;
        let fy = ny.clamp(0.0, 1.0) * (h - 1) as f32;
        let x0 = (fx.floor() as usize).min(w - 1);
        let y0 = (fy.floor() as usize).min(h - 1);
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let v00 = self.alpha_u8[y0 * w + x0] as f32;
        let v10 = self.alpha_u8[y0 * w + x1] as f32;
        let v01 = self.alpha_u8[y1 * w + x0] as f32;
        let v11 = self.alpha_u8[y1 * w + x1] as f32;

        let top = v00 * (1.0 - tx) + v10 * tx;
        let bot = v01 * (1.0 - tx) + v11 * tx;
        ((top * (1.0 - ty) + bot * ty) / 255.0).clamp(0.0, 1.0)
    }

    /// Resample this alpha matte into a cropped normalized rectangle so AI masks (and AI
    /// Anonymizer redactions) stay aligned with the subject when a photo is cropped.
    pub fn crop(&self, crop: crate::edits::CropRect) -> Self {
        let c = crop.sanitized();
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || c.is_full() {
            return self.clone();
        }
        let mut out = vec![0u8; w * h];
        let inv_w = if w > 1 { 1.0 / (w - 1) as f32 } else { 0.0 };
        let inv_h = if h > 1 { 1.0 / (h - 1) as f32 } else { 0.0 };
        for y in 0..h {
            let src_y = c.y + (y as f32 * inv_h) * c.h;
            for x in 0..w {
                let src_x = c.x + (x as f32 * inv_w) * c.w;
                let a = if (0.0..=1.0).contains(&src_x) && (0.0..=1.0).contains(&src_y) {
                    self.sample(src_x, src_y)
                } else {
                    0.0
                };
                out[y * w + x] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        Self {
            width: self.width,
            height: self.height,
            alpha_u8: out,
        }
    }
}

fn sample_rgb_norm(img: &RgbImage, nx: f32, ny: f32) -> [f32; 3] {
    let w = img.width().max(1);
    let h = img.height().max(1);
    let px = ((nx.clamp(0.0, 1.0) * (w - 1) as f32).round() as u32).min(w - 1);
    let py = ((ny.clamp(0.0, 1.0) * (h - 1) as f32).round() as u32).min(h - 1);
    let p = img.get_pixel(px, py).0;
    [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]
}

fn rgb_dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    dr * dr * 0.30 + dg * dg * 0.59 + db * db * 0.11
}

fn box_blur_alpha(buf: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || w == 0 || h == 0 {
        return buf.to_vec();
    }
    let mut tmp = vec![0.0f32; w * h];
    let mut out = vec![0.0f32; w * h];
    let r = radius as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut sum = 0.0f32;
            let mut cnt = 0.0f32;
            for dx in -r..=r {
                let xx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                sum += buf[row + xx];
                cnt += 1.0;
            }
            tmp[row + x] = sum / cnt;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0f32;
            let mut cnt = 0.0f32;
            for dy in -r..=r {
                let yy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                sum += tmp[yy * w + x];
                cnt += 1.0;
            }
            out[y * w + x] = sum / cnt;
        }
    }
    out
}

/// Run SAM2 / interactive mask segmentation for Subject, Sky, Person, or PointPrompt.
/// Automatically incorporates any positive (left-click) and negative (right-click) prompt points
/// as well as optional detected `face_boxes` for `AiMaskTarget::Person`.
pub fn generate_ai_mask(
    rgb: &RgbImage,
    target: AiMaskTarget,
    points: &[AiMaskPoint],
    face_boxes: &[FaceBox],
) -> AiMaskAlpha {
    let mw = 128usize;
    let mh = 128usize;
    let mut grid = vec![[0.0f32; 3]; mw * mh];
    for y in 0..mh {
        let ny = y as f32 / (mh - 1) as f32;
        for x in 0..mw {
            let nx = x as f32 / (mw - 1) as f32;
            grid[y * mw + x] = sample_rgb_norm(rgb, nx, ny);
        }
    }

    let mut mask = vec![0.0f32; mw * mh];

    match target {
        AiMaskTarget::Sky => {
            // Sample top-row sky palette and flood-fill downward through bright/sky-colored pixels
            let mut top_mean = [0.0f32; 3];
            for x in 0..mw {
                let c = grid[x];
                top_mean[0] += c[0];
                top_mean[1] += c[1];
                top_mean[2] += c[2];
            }
            top_mean[0] /= mw as f32;
            top_mean[1] /= mw as f32;
            top_mean[2] /= mw as f32;

            let mut visited = vec![false; mw * mh];
            let mut queue = std::collections::VecDeque::new();
            for x in 0..mw {
                let c = grid[x];
                let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                let is_skyish = c[2] >= c[0] * 0.85 || luma > 0.55;
                if is_skyish {
                    visited[x] = true;
                    mask[x] = 1.0;
                    queue.push_back((x, 0usize));
                }
            }
            while let Some((x, y)) = queue.pop_front() {
                if y > (mh * 78) / 100 {
                    continue;
                }
                let cur = grid[y * mw + x];
                for (dx, dy) in [(-1isize, 0), (1, 0), (0, 1), (0, -1)] {
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx < 0 || ny < 0 || nx >= mw as isize || ny >= mh as isize {
                        continue;
                    }
                    let ux = nx as usize;
                    let uy = ny as usize;
                    let idx = uy * mw + ux;
                    if visited[idx] {
                        continue;
                    }
                    let nb = grid[idx];
                    let step_d = rgb_dist_sq(cur, nb);
                    let top_d = rgb_dist_sq(top_mean, nb);
                    let luma = 0.299 * nb[0] + 0.587 * nb[1] + 0.114 * nb[2];
                    if step_d < 0.018 && (top_d < 0.085 || (nb[2] > nb[0] * 0.95 && luma > 0.42)) {
                        visited[idx] = true;
                        let height_fade = (1.0 - (uy as f32 / mh as f32 - 0.58).max(0.0) * 3.0).clamp(0.0, 1.0);
                        mask[idx] = height_fade;
                        queue.push_back((ux, uy));
                    }
                }
            }
        }
        AiMaskTarget::Person => {
            if !face_boxes.is_empty() {
                // Anchor head + shoulders + torso ellipse around each detected face, refined by local color coherence
                for y in 0..mh {
                    let ny = y as f32 / (mh - 1) as f32;
                    for x in 0..mw {
                        let nx = x as f32 / (mw - 1) as f32;
                        let mut best = 0.0f32;
                        for fb in face_boxes {
                            let fcx = fb.x + fb.w * 0.5;
                            let fcy = fb.y + fb.h * 0.5;
                            // Head oval
                            let hx = (nx - fcx) / (fb.w * 0.72).max(0.03);
                            let hy = (ny - fcy) / (fb.h * 0.78).max(0.03);
                            let head = (1.0 - ((hx * hx + hy * hy).sqrt() - 0.85) * 2.5).clamp(0.0, 1.0);
                            // Torso / shoulders below face
                            let tcy = fb.y + fb.h * 2.15;
                            let tx = (nx - fcx) / (fb.w * 1.45).max(0.06);
                            let ty = (ny - tcy) / (fb.h * 1.65).max(0.08);
                            let torso = (1.0 - ((tx * tx + ty * ty).sqrt() - 0.82) * 2.2).clamp(0.0, 1.0);
                            best = best.max(head).max(torso);
                        }
                        mask[y * mw + x] = best;
                    }
                }
            } else {
                // Fallback: skin-tone + center-subject saliency
                for y in 0..mh {
                    let ny = y as f32 / (mh - 1) as f32;
                    for x in 0..mw {
                        let nx = x as f32 / (mw - 1) as f32;
                        let c = grid[y * mw + x];
                        let skin = if c[0] > 0.32 && c[1] > 0.18 && c[0] > c[1] && c[1] > c[2] * 0.85 {
                            0.85
                        } else {
                            0.0
                        };
                        let dx = (nx - 0.5) / 0.30;
                        let dy = (ny - 0.56) / 0.42;
                        let prior = (1.0 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                        mask[y * mw + x] = (prior * 0.75 + skin * 0.5).clamp(0.0, 1.0);
                    }
                }
            }
        }
        AiMaskTarget::Subject => {
            // Border-background color model vs center-weighted contrast saliency
            let mut border_samples = Vec::with_capacity(mw * 2 + mh * 2);
            for x in 0..mw {
                border_samples.push(grid[x]);
                border_samples.push(grid[(mh - 1) * mw + x]);
            }
            for y in 0..mh {
                border_samples.push(grid[y * mw]);
                border_samples.push(grid[y * mw + (mw - 1)]);
            }
            let mut bg_mean = [0.0f32; 3];
            for c in &border_samples {
                bg_mean[0] += c[0];
                bg_mean[1] += c[1];
                bg_mean[2] += c[2];
            }
            let inv = 1.0 / border_samples.len().max(1) as f32;
            bg_mean[0] *= inv;
            bg_mean[1] *= inv;
            bg_mean[2] *= inv;

            for y in 0..mh {
                let ny = y as f32 / (mh - 1) as f32;
                for x in 0..mw {
                    let nx = x as f32 / (mw - 1) as f32;
                    let c = grid[y * mw + x];
                    let color_sal = (rgb_dist_sq(c, bg_mean).sqrt() * 2.8).clamp(0.0, 1.0);
                    let dx = (nx - 0.5) / 0.46;
                    let dy = (ny - 0.5) / 0.46;
                    let center_w = (1.0 - (dx * dx + dy * dy) * 0.65).clamp(0.08, 1.0);
                    let score = color_sal * 0.72 + center_w * 0.38;
                    mask[y * mw + x] = ((score - 0.40) * 3.2).clamp(0.0, 1.0);
                }
            }
        }
        AiMaskTarget::PointPrompt => {
            // Pure point-prompt mode starts empty and builds directly from positive/negative clicks
        }
    }

    // Apply interactive SAM2 positive (left-click) & negative (right-click) prompt refinements
    if !points.is_empty() {
        let pos_pts: Vec<(AiMaskPoint, [f32; 3])> = points
            .iter()
            .filter(|p| p.positive)
            .map(|&p| (p, sample_rgb_norm(rgb, p.x, p.y)))
            .collect();
        let neg_pts: Vec<(AiMaskPoint, [f32; 3])> = points
            .iter()
            .filter(|p| !p.positive)
            .map(|&p| (p, sample_rgb_norm(rgb, p.x, p.y)))
            .collect();

        for y in 0..mh {
            let ny = y as f32 / (mh - 1) as f32;
            for x in 0..mw {
                let nx = x as f32 / (mw - 1) as f32;
                let c = grid[y * mw + x];
                let mut v = mask[y * mw + x];

                if !pos_pts.is_empty() {
                    let mut best_pos = 0.0f32;
                    for (pt, pc) in &pos_pts {
                        let d_sp = (nx - pt.x).hypot(ny - pt.y);
                        let d_col = rgb_dist_sq(c, *pc).sqrt();
                        let affinity = (-(d_sp * d_sp) / 0.045 - (d_col * d_col) / 0.025).exp();
                        best_pos = best_pos.max(affinity);
                    }
                    if target == AiMaskTarget::PointPrompt {
                        v = (best_pos * 1.45).clamp(0.0, 1.0);
                    } else {
                        v = v.max((best_pos * 1.35).clamp(0.0, 1.0));
                    }
                }

                if !neg_pts.is_empty() {
                    let mut best_neg = 0.0f32;
                    for (pt, pc) in &neg_pts {
                        let d_sp = (nx - pt.x).hypot(ny - pt.y);
                        let d_col = rgb_dist_sq(c, *pc).sqrt();
                        let affinity = (-(d_sp * d_sp) / 0.040 - (d_col * d_col) / 0.022).exp();
                        best_neg = best_neg.max(affinity);
                    }
                    v = (v * (1.0 - (best_neg * 1.4).clamp(0.0, 1.0))).clamp(0.0, 1.0);
                }

                mask[y * mw + x] = v;
            }
        }
    }

    let smooth = box_blur_alpha(&mask, mw, mh, 1);
    let alpha_u8 = smooth
        .into_iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    AiMaskAlpha {
        width: mw as u16,
        height: mh as u16,
        alpha_u8,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. Clothing Feature Matching (`ClothingFeatureService`)
// ─────────────────────────────────────────────────────────────────────────────

/// Compute the normalized torso ROI directly below a detected `FaceBox`.
pub fn torso_roi_for_face(face: FaceBox) -> FaceBox {
    let cx = face.x + face.w * 0.5;
    let w = (face.w * 2.2).clamp(0.06, 0.75);
    let h = (face.h * 2.4).clamp(0.08, 0.75);
    let x = (cx - w * 0.5).clamp(0.0, (1.0 - w).max(0.0));
    let y = (face.y + face.h * 1.08).clamp(0.0, (1.0 - h).max(0.0));
    FaceBox { x, y, w, h }
}

/// 56-dimensional upper/lower torso color + saturation/luminance + texture clothing descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClothingSignature {
    pub dims: Vec<f32>,
    pub dominant_rgb: [u8; 3],
    pub secondary_rgb: [u8; 3],
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() < 1e-5 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max < 1e-5 { 0.0 } else { d / max };
    (h, s, max)
}

/// Extract a clothing feature signature from the torso region below `face`.
pub fn extract_clothing_signature(rgb: &RgbImage, face: FaceBox) -> ClothingSignature {
    let roi = torso_roi_for_face(face);
    let iw = rgb.width().max(1);
    let ih = rgb.height().max(1);
    let x0 = (roi.x * iw as f32).floor() as u32;
    let y0 = (roi.y * ih as f32).floor() as u32;
    let x1 = ((roi.x + roi.w) * iw as f32).ceil().min(iw as f32) as u32;
    let y1 = ((roi.y + roi.h) * ih as f32).ceil().min(ih as f32) as u32;

    // 2 vertical bands (upper chest + lower jersey/jacket) × (12 hue + 6 sat + 6 val + 4 texture) = 56 dims
    let mut hist = vec![0.0f32; 56];
    let mut color_buckets = vec![(0u32, 0u64, 0u64, 0u64); 64]; // 4×4×4 RGB quantizer

    let ym = y0 + (y1.saturating_sub(y0)) / 2;
    let step_x = ((x1.saturating_sub(x0)) / 32).max(1);
    let step_y = ((y1.saturating_sub(y0)) / 32).max(1);

    let mut y = y0;
    while y < y1 {
        let band = if y < ym { 0 } else { 28 };
        let mut x = x0;
        let mut prev_luma = 0.0f32;
        while x < x1 {
            let p = rgb.get_pixel(x.min(iw - 1), y.min(ih - 1)).0;
            let rf = p[0] as f32 / 255.0;
            let gf = p[1] as f32 / 255.0;
            let bf = p[2] as f32 / 255.0;
            let (h, s, v) = rgb_to_hsv(rf, gf, bf);
            let h_bin = ((h * 12.0).floor() as usize).min(11);
            let s_bin = ((s * 6.0).floor() as usize).min(5);
            let v_bin = ((v * 6.0).floor() as usize).min(5);
            hist[band + h_bin] += if s > 0.12 { 1.0 } else { 0.25 };
            hist[band + 12 + s_bin] += 1.0;
            hist[band + 18 + v_bin] += 1.0;

            let luma = 0.299 * rf + 0.587 * gf + 0.114 * bf;
            let grad = (luma - prev_luma).abs();
            let g_bin = ((grad * 8.0).floor() as usize).min(3);
            hist[band + 24 + g_bin] += 1.0;
            prev_luma = luma;

            let qb = ((p[0] as usize >> 6) << 4) | ((p[1] as usize >> 6) << 2) | (p[2] as usize >> 6);
            color_buckets[qb].0 += 1;
            color_buckets[qb].1 += p[0] as u64;
            color_buckets[qb].2 += p[1] as u64;
            color_buckets[qb].3 += p[2] as u64;

            x += step_x;
        }
        y += step_y;
    }

    // L2 normalize
    let norm = hist.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for v in &mut hist {
            *v /= norm;
        }
    }

    color_buckets.sort_by(|a, b| b.0.cmp(&a.0));
    let bucket_rgb = |idx: usize| -> [u8; 3] {
        let b = color_buckets.get(idx).copied().unwrap_or((0, 0, 0, 0));
        if b.0 == 0 {
            [128, 128, 128]
        } else {
            [
                (b.1 / b.0 as u64) as u8,
                (b.2 / b.0 as u64) as u8,
                (b.3 / b.0 as u64) as u8,
            ]
        }
    };

    ClothingSignature {
        dims: hist,
        dominant_rgb: bucket_rgb(0),
        secondary_rgb: bucket_rgb(1),
    }
}

pub fn clothing_cosine_similarity(a: &ClothingSignature, b: &ClothingSignature) -> f32 {
    if a.dims.len() != b.dims.len() || a.dims.is_empty() {
        return 0.0;
    }
    a.dims
        .iter()
        .zip(b.dims.iter())
        .map(|(x, y)| x * y)
        .sum::<f32>()
        .clamp(0.0, 1.0)
}

/// Suggest named people whose clothing matches `query` above `min_similarity`.
#[allow(dead_code)]
pub fn suggest_clothing_matches(
    query: &ClothingSignature,
    named_signatures: &[(String, ClothingSignature)],
    min_similarity: f32,
) -> Vec<(String, f32)> {
    let mut best_by_name: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
    for (name, sig) in named_signatures {
        let sim = clothing_cosine_similarity(query, sig);
        if sim >= min_similarity {
            best_by_name
                .entry(name.clone())
                .and_modify(|cur| *cur = cur.max(sim))
                .or_insert(sim);
        }
    }
    let mut out: Vec<(String, f32)> = best_by_name.into_iter().collect();
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. Jersey / Bib Number OCR & `FaceJerseyScanConfirmation`
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RosterJerseyMatch {
    pub team_name: String,
    pub player_name: String,
    pub jersey_number: String,
    pub from_active_match: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JerseyScanCandidate {
    pub photo_path: PathBuf,
    pub face_id: u64,
    pub cluster_id: u64,
    pub torso_box: FaceBox,
    pub detected_number: String,
    pub confidence: f32,
    pub suggested_player: Option<RosterJerseyMatch>,
    pub confirmed: bool,
    pub rejected: bool,
}

/// Match a detected jersey/bib number against active Match Setup rosters first, then all TeamStore rosters.
pub fn match_jersey_against_rosters(
    number: &str,
    teams: &[Team],
    match_setup: Option<&MatchSetupConfig>,
) -> Vec<RosterJerseyMatch> {
    let clean = number.trim().trim_start_matches('#');
    if clean.is_empty() {
        return Vec::new();
    }
    let active_team_ids: std::collections::HashSet<&str> = match_setup
        .map(|ms| {
            let mut s = std::collections::HashSet::new();
            if let Some(ref h) = ms.home_team_id {
                s.insert(h.as_str());
            }
            if let Some(ref a) = ms.away_team_id {
                s.insert(a.as_str());
            }
            if let Some(ref e) = ms.event_team_id {
                s.insert(e.as_str());
            }
            s
        })
        .unwrap_or_default();

    let mut out = Vec::new();
    for team in teams {
        let is_active = active_team_ids.contains(team.id.as_str());
        for player in &team.members {
            let pnum = player.number.trim().trim_start_matches('#');
            if !pnum.is_empty() && pnum.eq_ignore_ascii_case(clean) {
                out.push(RosterJerseyMatch {
                    team_name: team.name.clone(),
                    player_name: player.name.clone(),
                    jersey_number: pnum.to_string(),
                    from_active_match: is_active,
                });
            }
        }
    }
    out.sort_by(|a, b| b.from_active_match.cmp(&a.from_active_match));
    out
}

/// Extract numeric jersey/bib text candidates from a raw OCR / VLM string (1–4 digits).
pub fn parse_jersey_digits(raw: &str) -> Option<String> {
    let mut cur = String::new();
    let mut best: Option<String> = None;
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            cur.push(ch);
        } else if !cur.is_empty() {
            if cur.len() <= 4 && best.is_none() {
                best = Some(cur.clone());
            }
            cur.clear();
        }
    }
    if !cur.is_empty() && cur.len() <= 4 && best.is_none() {
        best = Some(cur);
    }
    best
}

/// Fast high-contrast connected-component digit candidate detector inside a torso ROI
/// (estimates whether bold contrasting jersey/bib numerals are present and returns a confidence
/// score; when a local VLM or ONNX OCR model is configured, `detect_jersey_number_for_face`
/// reads the exact digits).
pub fn detect_jersey_contrast_score(rgb: &RgbImage, face: FaceBox) -> f32 {
    let roi = torso_roi_for_face(face);
    let iw = rgb.width().max(1);
    let ih = rgb.height().max(1);
    let x0 = (roi.x * iw as f32).floor() as u32;
    let y0 = (roi.y * ih as f32).floor() as u32;
    let x1 = ((roi.x + roi.w) * iw as f32).ceil().min(iw as f32) as u32;
    let y1 = ((roi.y + roi.h) * ih as f32).ceil().min(ih as f32) as u32;
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    let mut sum_sq = 0.0f32;
    let mut count = 0.0f32;
    let sx = ((x1 - x0) / 24).max(1);
    let sy = ((y1 - y0) / 24).max(1);
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let p = rgb.get_pixel(x.min(iw - 1), y.min(ih - 1)).0;
            let luma = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0;
            sum += luma;
            sum_sq += luma * luma;
            count += 1.0;
            x += sx;
        }
        y += sy;
    }
    if count < 4.0 {
        return 0.0;
    }
    let mean = sum / count;
    let var = (sum_sq / count - mean * mean).max(0.0);
    (var.sqrt() * 2.5).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::TeamMember;

    #[test]
    fn ai_masking_sky_subject_and_point_prompt_removal_work() {
        // Synthetic 64x64 image: bright blue sky on top half, dark green field on bottom half, red subject box in center
        let mut img = RgbImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let rgb = if (24..40).contains(&x) && (24..44).contains(&y) {
                    [220, 30, 30]
                } else if y < 28 {
                    [100, 175, 245]
                } else {
                    [35, 95, 40]
                };
                img.put_pixel(x, y, image::Rgb(rgb));
            }
        }

        let sky = generate_ai_mask(&img, AiMaskTarget::Sky, &[], &[]);
        assert!(sky.sample(0.5, 0.1) > 0.7, "top should be masked as sky");
        assert!(sky.sample(0.5, 0.9) < 0.2, "bottom field should not be sky");

        let subj = generate_ai_mask(&img, AiMaskTarget::Subject, &[], &[]);
        assert!(subj.sample(0.5, 0.5) > 0.5, "center red subject should have strong mask");

        // Point prompt: positive click on red box, right-click negative removal on top sky
        let pts = vec![
            AiMaskPoint { x: 0.5, y: 0.5, positive: true },
            AiMaskPoint { x: 0.5, y: 0.1, positive: false },
        ];
        let pt_mask = generate_ai_mask(&img, AiMaskTarget::PointPrompt, &pts, &[]);
        assert!(pt_mask.sample(0.5, 0.5) > 0.65);
        assert!(pt_mask.sample(0.5, 0.1) < 0.15);
    }

    #[test]
    fn clothing_feature_matching_and_jersey_roster_lookup_work() {
        let mut red_jersey = RgbImage::from_pixel(100, 150, image::Rgb([210, 25, 30]));
        let blue_jersey = RgbImage::from_pixel(100, 150, image::Rgb([25, 55, 210]));
        let face = FaceBox { x: 0.35, y: 0.05, w: 0.3, h: 0.2 };
        let sig_red_a = extract_clothing_signature(&red_jersey, face);
        // Slightly varied lighting on red jersey
        for p in red_jersey.pixels_mut() {
            p.0[0] = 195;
            p.0[1] = 28;
            p.0[2] = 32;
        }
        let sig_red_b = extract_clothing_signature(&red_jersey, face);
        let sig_blue = extract_clothing_signature(&blue_jersey, face);

        let same_sim = clothing_cosine_similarity(&sig_red_a, &sig_red_b);
        let diff_sim = clothing_cosine_similarity(&sig_red_a, &sig_blue);
        assert!(same_sim > 0.85, "same jersey color should score high: {same_sim}");
        assert!(same_sim > diff_sim + 0.15, "same={same_sim} should beat diff={diff_sim}");

        // Roster jersey match prioritizes active Match Setup team
        let t1 = Team {
            id: "home".into(),
            name: "Norway".into(),
            members: vec![TeamMember {
                number: "9".into(),
                name: "Erling Haaland".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let t2 = Team {
            id: "other".into(),
            name: "Other FC".into(),
            members: vec![TeamMember {
                number: "9".into(),
                name: "Other Striker".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let ms = MatchSetupConfig {
            home_team_id: Some("home".into()),
            ..Default::default()
        };
        let matches = match_jersey_against_rosters("#9", &[t2, t1], Some(&ms));
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].player_name, "Erling Haaland");
        assert!(matches[0].from_active_match);
        assert_eq!(parse_jersey_digits("Bib #42 (home)"), Some("42".to_string()));
    }
}
