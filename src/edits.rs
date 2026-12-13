use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Non-destructive editing parameters for a photo.
/// Serialized cleanly to Greycard-style JSON sidecar files alongside photos.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditSettings {
    /// Exposure compensation in EV stops (-5.0 ..= +5.0)
    pub exposure: f32,
    /// Contrast adjustment (-100.0 ..= +100.0)
    pub contrast: f32,
    /// Highlight recovery / boost (-100.0 ..= +100.0)
    pub highlights: f32,
    /// Shadow lift / deepen (-100.0 ..= +100.0)
    pub shadows: f32,
    /// White balance temperature: cool (-100.0) to warm (+100.0)
    pub temperature: f32,
    /// White balance tint: green (-100.0) to magenta (+100.0)
    pub tint: f32,
    /// Global saturation (-100.0 ..= +100.0)
    pub saturation: f32,
    /// Smart vibrance favoring less-saturated tones (-100.0 ..= +100.0)
    pub vibrance: f32,
}

impl Default for EditSettings {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
        }
    }
}

impl EditSettings {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    pub fn sidecar_path(photo_path: &Path) -> PathBuf {
        let mut os = photo_path.as_os_str().to_os_string();
        os.push(".edits.json");
        PathBuf::from(os)
    }

    pub fn load_sidecar(photo_path: &Path) -> Option<Self> {
        let path = Self::sidecar_path(photo_path);
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_sidecar(&self, photo_path: &Path) -> std::io::Result<()> {
        let path = Self::sidecar_path(photo_path);
        if self.is_identity() {
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
            return Ok(());
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(path, json)
    }
}

/// 64-bin RGB + luminance histogram computed from rendered BGRA8 output.
#[derive(Debug, Clone)]
pub struct Histogram {
    pub bins_r: [f32; 64],
    pub bins_g: [f32; 64],
    pub bins_b: [f32; 64],
}

impl Histogram {
    pub fn from_bgra8(bgra: &[u8]) -> Self {
        let mut r_counts = [0u32; 64];
        let mut g_counts = [0u32; 64];
        let mut b_counts = [0u32; 64];

        // Stride by 4 pixels for sub-millisecond live histogram updates
        for px in bgra.chunks_exact(16) {
            b_counts[(px[0] >> 2) as usize] += 1;
            g_counts[(px[1] >> 2) as usize] += 1;
            r_counts[(px[2] >> 2) as usize] += 1;
        }

        let max_val = r_counts
            .iter()
            .chain(g_counts.iter())
            .chain(b_counts.iter())
            .copied()
            .max()
            .unwrap_or(1)
            .max(1) as f32;

        let mut bins_r = [0.0f32; 64];
        let mut bins_g = [0.0f32; 64];
        let mut bins_b = [0.0f32; 64];
        for i in 0..64 {
            bins_r[i] = (r_counts[i] as f32 / max_val).sqrt();
            bins_g[i] = (g_counts[i] as f32 / max_val).sqrt();
            bins_b[i] = (b_counts[i] as f32 / max_val).sqrt();
        }
        Self {
            bins_r,
            bins_g,
            bins_b,
        }
    }
}

/// Linear-light floating-point RGB image buffer (`[r, g, b, r, g, b, ...]`).
/// Values are scene-referred linear light (nominally 0.0..=1.0, may exceed 1.0 for RAW headroom).
#[derive(Debug, Clone)]
pub struct LinearImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<f32>,
}

impl LinearImage {
    pub fn new(width: u32, height: u32, pixels: Vec<f32>) -> Self {
        debug_assert_eq!(pixels.len(), (width as usize) * (height as usize) * 3);
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Convert an 8-bit sRGB RGB buffer into a linear-light `f32` buffer using a precomputed LUT.
    pub fn from_srgb_rgb8(width: u32, height: u32, rgb: &[u8]) -> Self {
        let lut = srgb_u8_to_linear_lut();
        let mut pixels = vec![0.0f32; rgb.len()];
        pixels
            .par_chunks_mut(4096 * 3)
            .zip(rgb.par_chunks(4096 * 3))
            .for_each(|(dst, src)| {
                for (d, &s) in dst.iter_mut().zip(src.iter()) {
                    *d = lut[s as usize];
                }
            });
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Convert a 16-bit linear RGB buffer (`0..=65535`) into `LinearImage`.
    #[allow(dead_code)]
    pub fn from_linear_rgb16(width: u32, height: u32, rgb16: &[u16]) -> Self {
        let inv = 1.0 / 65535.0;
        let mut pixels = vec![0.0f32; rgb16.len()];
        pixels
            .par_chunks_mut(4096 * 3)
            .zip(rgb16.par_chunks(4096 * 3))
            .for_each(|(dst, src)| {
                for (d, &s) in dst.iter_mut().zip(src.iter()) {
                    *d = (s as f32) * inv;
                }
            });
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Convert a 16-bit sRGB RGB buffer (`0..=65535`) into linear-light `f32`.
    pub fn from_srgb_rgb16(width: u32, height: u32, rgb16: &[u16]) -> Self {
        let inv = 1.0 / 65535.0;
        let mut pixels = vec![0.0f32; rgb16.len()];
        pixels
            .par_chunks_mut(4096 * 3)
            .zip(rgb16.par_chunks(4096 * 3))
            .for_each(|(dst, src)| {
                for (d, &s) in dst.iter_mut().zip(src.iter()) {
                    *d = srgb_to_linear((s as f32) * inv);
                }
            });
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Downscale in linear light so the longest edge is at most `max_edge`.
    /// Uses fast area-averaging when downscaling by >= 2x or bilinear sampling otherwise.
    pub fn downscale_max_edge(&self, max_edge: u32) -> Self {
        let longest = self.width.max(self.height);
        if longest <= max_edge || self.width == 0 || self.height == 0 {
            return self.clone();
        }

        let scale = (max_edge as f32) / (longest as f32);
        let new_w = ((self.width as f32) * scale).round().max(1.0) as u32;
        let new_h = ((self.height as f32) * scale).round().max(1.0) as u32;

        let src_w = self.width as usize;
        let src_h = self.height as usize;
        let dst_w = new_w as usize;
        let dst_h = new_h as usize;

        let mut out = vec![0.0f32; dst_w * dst_h * 3];
        let x_ratio = (src_w as f32) / (dst_w as f32);
        let y_ratio = (src_h as f32) / (dst_h as f32);

        out.par_chunks_mut(dst_w * 3)
            .enumerate()
            .for_each(|(dy, row)| {
                let sy0 = ((dy as f32) * y_ratio) as usize;
                let sy1 = ((((dy + 1) as f32) * y_ratio).ceil() as usize)
                    .max(sy0 + 1)
                    .min(src_h);

                for dx in 0..dst_w {
                    let sx0 = ((dx as f32) * x_ratio) as usize;
                    let sx1 = ((((dx + 1) as f32) * x_ratio).ceil() as usize)
                        .max(sx0 + 1)
                        .min(src_w);

                    let mut r = 0.0f32;
                    let mut g = 0.0f32;
                    let mut b = 0.0f32;
                    let mut count = 0.0f32;

                    for sy in sy0..sy1 {
                        let row_off = sy * src_w * 3;
                        for sx in sx0..sx1 {
                            let idx = row_off + sx * 3;
                            r += self.pixels[idx];
                            g += self.pixels[idx + 1];
                            b += self.pixels[idx + 2];
                            count += 1.0;
                        }
                    }

                    let inv = 1.0 / count;
                    let out_idx = dx * 3;
                    row[out_idx] = r * inv;
                    row[out_idx + 1] = g * inv;
                    row[out_idx + 2] = b * inv;
                }
            });

        Self {
            width: new_w,
            height: new_h,
            pixels: out,
        }
    }

    /// Render the linear image with `EditSettings` directly into BGRA8 pixels
    /// suitable for GPUI's `RenderImage` without an extra channel-swap pass.
    pub fn render_bgra8(&self, settings: &EditSettings) -> Vec<u8> {
        let params = PrecomputedParams::from_settings(settings);
        let lut = linear_to_srgb_lut();
        let pixel_count = (self.width as usize) * (self.height as usize);
        let mut bgra = vec![0u8; pixel_count * 4];

        bgra.par_chunks_mut(4096 * 4)
            .zip(self.pixels.par_chunks(4096 * 3))
            .for_each(|(dst_chunk, src_chunk)| {
                for (dst, src) in dst_chunk.chunks_exact_mut(4).zip(src_chunk.chunks_exact(3)) {
                    let (r, g, b) = process_pixel(src[0], src[1], src[2], &params);
                    dst[0] = linear_to_srgb_fast(b, lut);
                    dst[1] = linear_to_srgb_fast(g, lut);
                    dst[2] = linear_to_srgb_fast(r, lut);
                    dst[3] = 255;
                }
            });

        bgra
    }

    /// Render the linear image with `EditSettings` into RGB8 pixels for JPEG/PNG export.
    pub fn render_rgb8(&self, settings: &EditSettings) -> Vec<u8> {
        let params = PrecomputedParams::from_settings(settings);
        let lut = linear_to_srgb_lut();
        let pixel_count = (self.width as usize) * (self.height as usize);
        let mut rgb = vec![0u8; pixel_count * 3];

        rgb.par_chunks_mut(4096 * 3)
            .zip(self.pixels.par_chunks(4096 * 3))
            .for_each(|(dst_chunk, src_chunk)| {
                for (dst, src) in dst_chunk.chunks_exact_mut(3).zip(src_chunk.chunks_exact(3)) {
                    let (r, g, b) = process_pixel(src[0], src[1], src[2], &params);
                    dst[0] = linear_to_srgb_fast(r, lut);
                    dst[1] = linear_to_srgb_fast(g, lut);
                    dst[2] = linear_to_srgb_fast(b, lut);
                }
            });

        rgb
    }
}

#[derive(Clone, Copy)]
struct PrecomputedParams {
    exposure_mult: f32,
    wb_r: f32,
    wb_g: f32,
    wb_b: f32,
    contrast_factor: f32,
    highlights: f32,
    shadows: f32,
    sat_factor: f32,
    vibrance: f32,
    apply_tone: bool,
    apply_color: bool,
    is_identity: bool,
}

impl PrecomputedParams {
    fn from_settings(s: &EditSettings) -> Self {
        let exposure_mult = 2.0f32.powf(s.exposure);

        // White balance multipliers in linear RGB, normalized around luminance
        let temp = s.temperature / 100.0; // -1..1
        let tint = s.tint / 100.0; // -1..1
        let wb_r = (1.0 + temp * 0.35 + tint * 0.15).max(0.2);
        let wb_g = (1.0 - tint * 0.25).max(0.2);
        let wb_b = (1.0 - temp * 0.35 + tint * 0.15).max(0.2);
        let wb_luma = 0.2126 * wb_r + 0.7152 * wb_g + 0.0722 * wb_b;

        let contrast_factor = 1.0 + (s.contrast / 100.0) * 0.85;
        let highlights = s.highlights / 100.0;
        let shadows = s.shadows / 100.0;
        let sat_factor = 1.0 + (s.saturation / 100.0);
        let vibrance = s.vibrance / 100.0;

        Self {
            exposure_mult,
            wb_r: wb_r / wb_luma,
            wb_g: wb_g / wb_luma,
            wb_b: wb_b / wb_luma,
            contrast_factor,
            highlights,
            shadows,
            sat_factor,
            vibrance,
            apply_tone: s.contrast != 0.0 || s.highlights != 0.0 || s.shadows != 0.0,
            apply_color: s.saturation != 0.0 || s.vibrance != 0.0,
            is_identity: s.is_identity(),
        }
    }
}

#[inline(always)]
fn process_pixel(r: f32, g: f32, b: f32, p: &PrecomputedParams) -> (f32, f32, f32) {
    // 1. Exposure & White Balance in linear light
    let mut r = (r * p.exposure_mult * p.wb_r).max(0.0);
    let mut g = (g * p.exposure_mult * p.wb_g).max(0.0);
    let mut b = (b * p.exposure_mult * p.wb_b).max(0.0);

    // 2. Tone shaping (Highlights / Shadows / Contrast) around perceptual middle gray (0.18 linear)
    if p.apply_tone {
        let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-6);
        let mut target_luma = luma;

        // Shadows: smooth weight strongest in dark tones (< 0.25 linear)
        if p.shadows != 0.0 {
            let shadow_w = (1.0 - (luma / 0.35).min(1.0)).powi(2);
            let mult = 2.0f32.powf(p.shadows * 1.4 * shadow_w);
            target_luma *= mult;
        }

        // Highlights: smooth weight strongest in bright tones (> 0.30 linear)
        if p.highlights != 0.0 {
            let hi_t = ((luma - 0.20) / 0.80).clamp(0.0, 1.5);
            let hi_w = hi_t * hi_t / (1.0 + hi_t * hi_t);
            let mult = 2.0f32.powf(p.highlights * 1.5 * hi_w);
            target_luma *= mult;
        }

        // Contrast around 18% middle gray in linear light
        if (p.contrast_factor - 1.0).abs() > 1e-4 {
            const PIVOT: f32 = 0.18;
            target_luma = PIVOT * (target_luma / PIVOT).max(1e-6).powf(p.contrast_factor);
        }

        let ratio = (target_luma / luma).clamp(0.0, 16.0);
        r *= ratio;
        g *= ratio;
        b *= ratio;
    }

    // Soft highlight roll-off above 0.96 when edits are active so pushed RAW highlights
    // recover smoothly instead of hard-clipping, while unedited 0..=1 images remain exact.
    if !p.is_identity && (r > 0.96 || g > 0.96 || b > 0.96) {
        r = soft_clip(r);
        g = soft_clip(g);
        b = soft_clip(b);
    }

    // 3. Saturation & Vibrance
    if p.apply_color {
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = if max_c > 1e-5 {
            (max_c - min_c) / max_c
        } else {
            0.0
        };

        // Vibrance boosts muted colors more than already-saturated ones
        let vib_boost = p.vibrance * (1.0 - chroma);
        let sat = (p.sat_factor + vib_boost).max(0.0);

        r = (luma + (r - luma) * sat).max(0.0);
        g = (luma + (g - luma) * sat).max(0.0);
        b = (luma + (b - luma) * sat).max(0.0);
    }

    (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
}

#[inline(always)]
fn soft_clip(x: f32) -> f32 {
    if x <= 0.96 {
        x
    } else {
        // Smooth asymptotic shoulder from 0.96 -> 1.0
        0.96 + 0.04 * ((x - 0.96) / (0.04 + (x - 0.96)))
    }
}

#[inline(always)]
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline(always)]
fn linear_to_srgb_exact(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

const SRGB_LUT_SIZE: usize = 4096;

fn srgb_u8_to_linear_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0.0f32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = srgb_to_linear((i as f32) / 255.0);
        }
        table
    })
}

fn linear_to_srgb_lut() -> &'static [u8; SRGB_LUT_SIZE + 1] {
    static LUT: OnceLock<[u8; SRGB_LUT_SIZE + 1]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0u8; SRGB_LUT_SIZE + 1];
        for (i, slot) in table.iter_mut().enumerate() {
            let lin = (i as f32) / (SRGB_LUT_SIZE as f32);
            *slot = (linear_to_srgb_exact(lin) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        table
    })
}

#[inline(always)]
fn linear_to_srgb_fast(linear: f32, lut: &[u8; SRGB_LUT_SIZE + 1]) -> u8 {
    let idx = (linear.clamp(0.0, 1.0) * (SRGB_LUT_SIZE as f32)) as usize;
    lut[idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_roundtrip_srgb() {
        let rgb = vec![0, 128, 255, 64, 180, 32];
        let lin = LinearImage::from_srgb_rgb8(2, 1, &rgb);
        let out = lin.render_rgb8(&EditSettings::default());
        for (a, b) in rgb.iter().zip(out.iter()) {
            assert!(
                (*a as i32 - *b as i32).abs() <= 2,
                "mismatch: expected {a}, got {b}"
            );
        }
    }

    #[test]
    fn bgra_channel_order_matches_rgb() {
        let rgb = vec![240, 100, 20];
        let lin = LinearImage::from_srgb_rgb8(1, 1, &rgb);
        let bgra = lin.render_bgra8(&EditSettings::default());
        assert!((bgra[0] as i32 - 20).abs() <= 2); // B
        assert!((bgra[1] as i32 - 100).abs() <= 2); // G
        assert!((bgra[2] as i32 - 240).abs() <= 2); // R
        assert_eq!(bgra[3], 255); // A
    }

    #[test]
    fn exposure_increases_brightness() {
        let lin = LinearImage::new(1, 1, vec![0.18, 0.18, 0.18]);
        let base = lin.render_rgb8(&EditSettings::default());
        let boosted = lin.render_rgb8(&EditSettings {
            exposure: 1.0,
            ..Default::default()
        });
        assert!(boosted[0] > base[0] + 30);
    }

    #[test]
    fn downscale_preserves_aspect() {
        let lin = LinearImage::new(400, 200, vec![0.2; 400 * 200 * 3]);
        let small = lin.downscale_max_edge(100);
        assert_eq!(small.width, 100);
        assert_eq!(small.height, 50);
    }

    #[test]
    fn linear_rgb16_conversion_and_proxy_speed() {
        let lin = LinearImage::from_linear_rgb16(1, 1, &[32768, 65535, 0]);
        assert!((lin.pixels[0] - 0.5).abs() < 1e-3);
        assert!((lin.pixels[1] - 1.0).abs() < 1e-3);
        assert_eq!(lin.pixels[2], 0.0);

        // Benchmark a realistic 2048x1365 (2.8 MP) editing proxy pass with all sliders active
        let proxy = LinearImage::new(2048, 1365, vec![0.18; 2048 * 1365 * 3]);
        let settings = EditSettings {
            exposure: 0.75,
            contrast: 25.0,
            highlights: -40.0,
            shadows: 35.0,
            temperature: 18.0,
            tint: -6.0,
            saturation: 12.0,
            vibrance: 20.0,
        };
        let t0 = std::time::Instant::now();
        let bgra = proxy.render_bgra8(&settings);
        let elapsed_ms = t0.elapsed().as_secs_f32() * 1000.0;
        assert_eq!(bgra.len(), 2048 * 1365 * 4);
        eprintln!("2.8 MP linear edit pass (all sliders active): {elapsed_ms:.2} ms");
    }
}
