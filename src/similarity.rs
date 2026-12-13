use image::DynamicImage;

/// Compact pure-Rust local visual fingerprint combining spatial color layout,
/// global color palette histogram, quadrant edge orientations, and aspect ratio.
///
/// Designed for rapid burst grouping and visual similarity sorting in photojournalism culling.
#[derive(Debug, Clone)]
pub struct VisualFingerprint {
    /// 4×4 spatial grid × (Y, Cb, Cr) perceptual color moments (L2-normalized).
    pub spatial: [f32; 48],
    /// Global 3×3×3 quantized RGB color histogram (L2-normalized).
    pub color_hist: [f32; 27],
    /// 2×2 quadrant × 4-direction edge orientation histogram (L2-normalized).
    pub edge_hist: [f32; 16],
    /// Width / height ratio.
    pub aspect: f32,
}

impl VisualFingerprint {
    /// Extract a visual fingerprint directly from a BGRA8 image buffer (zero extra decoding).
    pub fn from_bgra8(bgra: &[u8], width: u32, height: u32) -> Self {
        let w = width as usize;
        let h = height as usize;
        if w < 4 || h < 4 || bgra.len() < w * h * 4 {
            return Self::empty();
        }

        // Sample onto a fast 64×64 analysis grid for O(1) cost regardless of input resolution
        const G: usize = 64;
        let mut luma = [0.0f32; G * G];
        let mut spatial = [0.0f32; 48];
        let mut color_hist = [0.0f32; 27];
        let mut cell_counts = [0.0f32; 16];

        for gy in 0..G {
            let sy = (gy * h) / G;
            let row = sy * w * 4;
            let cell_y = (gy * 4) / G;
            for gx in 0..G {
                let sx = (gx * w) / G;
                let idx = row + sx * 4;
                let b = bgra[idx] as f32 / 255.0;
                let g = bgra[idx + 1] as f32 / 255.0;
                let r = bgra[idx + 2] as f32 / 255.0;

                let y = 0.299 * r + 0.587 * g + 0.114 * b;
                let cb = -0.168736 * r - 0.331264 * g + 0.5 * b;
                let cr = 0.5 * r - 0.418688 * g - 0.081312 * b;
                luma[gy * G + gx] = y;

                let cell_x = (gx * 4) / G;
                let cell = cell_y * 4 + cell_x;
                spatial[cell * 3] += y;
                spatial[cell * 3 + 1] += cb * 2.0;
                spatial[cell * 3 + 2] += cr * 2.0;
                cell_counts[cell] += 1.0;

                let rb = ((r * 2.999) as usize).min(2);
                let gb = ((g * 2.999) as usize).min(2);
                let bb = ((b * 2.999) as usize).min(2);
                color_hist[rb * 9 + gb * 3 + bb] += 1.0;
            }
        }

        for c in 0..16 {
            let inv = 1.0 / cell_counts[c].max(1.0);
            spatial[c * 3] *= inv;
            spatial[c * 3 + 1] *= inv;
            spatial[c * 3 + 2] *= inv;
        }

        // 2×2 quadrant × 4-direction edge orientation histogram
        let mut edge_hist = [0.0f32; 16];
        for gy in 1..(G - 1) {
            let qy = (gy * 2) / G;
            for gx in 1..(G - 1) {
                let qx = (gx * 2) / G;
                let dx = luma[gy * G + (gx + 1)] - luma[gy * G + (gx - 1)];
                let dy = luma[(gy + 1) * G + gx] - luma[(gy - 1) * G + gx];
                let mag = (dx * dx + dy * dy).sqrt();
                if mag < 0.015 {
                    continue;
                }
                let q = qy * 2 + qx;
                let abs_x = dx.abs();
                let abs_y = dy.abs();
                let bin = if abs_x > abs_y * 1.8 {
                    0 // vertical edge
                } else if abs_y > abs_x * 1.8 {
                    1 // horizontal edge
                } else if dx * dy >= 0.0 {
                    2 // diagonal +
                } else {
                    3 // diagonal -
                };
                edge_hist[q * 4 + bin] += mag;
            }
        }

        normalize(&mut spatial);
        normalize(&mut color_hist);
        normalize(&mut edge_hist);

        Self {
            spatial,
            color_hist,
            edge_hist,
            aspect: width as f32 / height.max(1) as f32,
        }
    }

    /// Extract a visual fingerprint from a decoded `DynamicImage`.
    #[allow(dead_code)]
    pub fn from_dynamic(img: &DynamicImage) -> Self {
        let small = img.thumbnail(160, 160);
        let (w, h, bgra) = crate::decoder::dynamic_to_bgra8(&small);
        Self::from_bgra8(&bgra, w, h)
    }

    fn empty() -> Self {
        Self {
            spatial: [0.0; 48],
            color_hist: [0.0; 27],
            edge_hist: [0.0; 16],
            aspect: 1.0,
        }
    }

    /// Compute perceptual visual similarity score (`0.0..=1.0`) against `other`.
    pub fn similarity(&self, other: &Self) -> f32 {
        let spatial_sim = dot(&self.spatial, &other.spatial).clamp(0.0, 1.0);
        let color_sim = dot(&self.color_hist, &other.color_hist).clamp(0.0, 1.0);
        let edge_sim = dot(&self.edge_hist, &other.edge_hist).clamp(0.0, 1.0);
        let aspect_ratio = (self.aspect.min(other.aspect) / self.aspect.max(other.aspect).max(1e-3))
            .clamp(0.0, 1.0);

        (0.46 * spatial_sim + 0.30 * color_sim + 0.19 * edge_sim + 0.05 * aspect_ratio)
            .clamp(0.0, 1.0)
    }
}

fn normalize(v: &mut [f32]) {
    let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bgra_gradient(w: u32, h: u32, r_bias: u8, b_bias: u8, invert_x: bool) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let fx = if invert_x { w - 1 - x } else { x } as f32 / w as f32;
                let fy = y as f32 / h as f32;
                let idx = ((y * w + x) * 4) as usize;
                out[idx] = ((fy * 120.0) as u8).saturating_add(b_bias);
                out[idx + 1] = ((fx * 150.0) as u8).saturating_add(20);
                out[idx + 2] = ((fx * 180.0) as u8).saturating_add(r_bias);
                out[idx + 3] = 255;
            }
        }
        out
    }

    #[test]
    fn similar_scenes_rank_far_above_unrelated_scenes() {
        let ref_img = make_bgra_gradient(96, 64, 50, 10, false);
        let burst_variant = make_bgra_gradient(96, 64, 62, 16, false);
        let opposite_scene = make_bgra_gradient(64, 96, 0, 130, true);

        let fp_ref = VisualFingerprint::from_bgra8(&ref_img, 96, 64);
        let fp_burst = VisualFingerprint::from_bgra8(&burst_variant, 96, 64);
        let fp_other = VisualFingerprint::from_bgra8(&opposite_scene, 64, 96);

        let sim_self = fp_ref.similarity(&fp_ref);
        let sim_burst = fp_ref.similarity(&fp_burst);
        let sim_other = fp_ref.similarity(&fp_other);

        assert!(sim_self > 0.99);
        assert!(
            sim_burst > sim_other + 0.15,
            "expected burst ({sim_burst:.3}) >> unrelated ({sim_other:.3})"
        );
    }
}
