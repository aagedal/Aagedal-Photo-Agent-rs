use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const DEFAULT_TONE_CURVE: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// Normalized non-destructive crop rectangle (`0.0..=1.0`) in post-rotation image space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CropRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Default for CropRect {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        }
    }
}

impl CropRect {
    pub fn is_full(&self) -> bool {
        self.x.abs() < 1e-3
            && self.y.abs() < 1e-3
            && (self.w - 1.0).abs() < 1e-3
            && (self.h - 1.0).abs() < 1e-3
    }

    pub fn sanitized(self) -> Self {
        let x = self.x.clamp(0.0, 0.95);
        let y = self.y.clamp(0.0, 0.95);
        let w = self.w.clamp(0.05, 1.0 - x);
        let h = self.h.clamp(0.05, 1.0 - y);
        Self { x, y, w, h }
    }

    /// Compute a centered crop matching `target_aspect = width / height` on an image of `img_w x img_h`.
    pub fn centered_for_aspect(img_w: u32, img_h: u32, target_aspect: f32) -> Self {
        if img_w == 0 || img_h == 0 || target_aspect <= 0.01 {
            return Self::default();
        }
        let img_aspect = img_w as f32 / img_h as f32;
        if (img_aspect - target_aspect).abs() < 1e-3 {
            return Self::default();
        }
        if img_aspect > target_aspect {
            // Too wide -> trim left & right
            let w = (target_aspect / img_aspect).clamp(0.05, 1.0);
            Self {
                x: (1.0 - w) * 0.5,
                y: 0.0,
                w,
                h: 1.0,
            }
        } else {
            // Too tall -> trim top & bottom
            let h = (img_aspect / target_aspect).clamp(0.05, 1.0);
            Self {
                x: 0.0,
                y: (1.0 - h) * 0.5,
                w: 1.0,
                h,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropPreset {
    Full,
    Ratio3x2,
    Ratio4x3,
    Ratio16x9,
    Ratio1x1,
    Ratio4x5,
    Ratio2x3,
}

impl CropPreset {
    pub const ALL: [CropPreset; 7] = [
        Self::Full,
        Self::Ratio3x2,
        Self::Ratio4x3,
        Self::Ratio16x9,
        Self::Ratio1x1,
        Self::Ratio4x5,
        Self::Ratio2x3,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Ratio3x2 => "3:2",
            Self::Ratio4x3 => "4:3",
            Self::Ratio16x9 => "16:9",
            Self::Ratio1x1 => "1:1",
            Self::Ratio4x5 => "4:5",
            Self::Ratio2x3 => "2:3",
        }
    }

    pub fn aspect_ratio(self) -> Option<f32> {
        match self {
            Self::Full => None,
            Self::Ratio3x2 => Some(3.0 / 2.0),
            Self::Ratio4x3 => Some(4.0 / 3.0),
            Self::Ratio16x9 => Some(16.0 / 9.0),
            Self::Ratio1x1 => Some(1.0),
            Self::Ratio4x5 => Some(4.0 / 5.0),
            Self::Ratio2x3 => Some(2.0 / 3.0),
        }
    }
}

/// Visual style for a non-destructive privacy redaction region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RedactStyle {
    #[default]
    Mosaic,
    Blur,
    Blackout,
}

impl RedactStyle {
    pub const ALL: [RedactStyle; 3] = [Self::Mosaic, Self::Blur, Self::Blackout];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mosaic => "Mosaic",
            Self::Blur => "Blur",
            Self::Blackout => "Blackout",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Mosaic => "mosaic",
            Self::Blur => "blur",
            Self::Blackout => "blackout",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "blur" => Self::Blur,
            "blackout" | "black" => Self::Blackout,
            _ => Self::Mosaic,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Mosaic => Self::Blur,
            Self::Blur => Self::Blackout,
            Self::Blackout => Self::Mosaic,
        }
    }
}

/// Normalized non-destructive privacy redaction box (`0.0..=1.0`) in post-rotation image space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RedactRegion {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub style: RedactStyle,
}

impl Default for RedactRegion {
    fn default() -> Self {
        Self {
            x: 0.35,
            y: 0.35,
            w: 0.2,
            h: 0.2,
            style: RedactStyle::Mosaic,
        }
    }
}

impl RedactRegion {
    pub fn sanitized(self) -> Self {
        let x = self.x.clamp(0.0, 0.98);
        let y = self.y.clamp(0.0, 0.98);
        let w = self.w.clamp(0.02, 1.0 - x);
        let h = self.h.clamp(0.02, 1.0 - y);
        Self {
            x,
            y,
            w,
            h,
            style: self.style,
        }
    }

    /// Project this region into cropped image space (returns `None` if fully outside `crop`).
    pub fn project_into_crop(self, crop: CropRect) -> Option<Self> {
        let c = crop.sanitized();
        let x0 = ((self.x - c.x) / c.w).clamp(0.0, 1.0);
        let y0 = ((self.y - c.y) / c.h).clamp(0.0, 1.0);
        let x1 = ((self.x + self.w - c.x) / c.w).clamp(0.0, 1.0);
        let y1 = ((self.y + self.h - c.y) / c.h).clamp(0.0, 1.0);
        if x1 - x0 < 0.005 || y1 - y0 < 0.005 {
            return None;
        }
        Some(Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
            style: self.style,
        })
    }

    pub fn serialize_list(list: &[Self]) -> String {
        list.iter()
            .map(|r| {
                let s = r.sanitized();
                format!(
                    "{}:{:.4},{:.4},{:.4},{:.4}",
                    s.style.code(),
                    s.x,
                    s.y,
                    s.w,
                    s.h
                )
            })
            .collect::<Vec<_>>()
            .join(";")
    }

    pub fn parse_list(raw: &str) -> Vec<Self> {
        let mut out = Vec::new();
        for item in raw.split(';') {
            let trimmed = item.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((style_str, coords_str)) = trimmed.split_once(':') else {
                continue;
            };
            let nums: Vec<f32> = coords_str
                .split(',')
                .filter_map(|p| p.trim().parse::<f32>().ok())
                .collect();
            if nums.len() == 4 {
                out.push(
                    Self {
                        x: nums[0],
                        y: nums[1],
                        w: nums[2],
                        h: nums[3],
                        style: RedactStyle::from_code(style_str),
                    }
                    .sanitized(),
                );
            }
        }
        out
    }
}

/// Non-destructive editing parameters for a photo (no gen-AI).
/// Persisted in the photo's XMP (`apa:` namespace) and compatible with legacy `.edits.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditSettings {
    // Exposure
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,

    // Color
    pub temperature: f32,
    pub tint: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub density: f32,

    // Detail
    pub sharpness: f32,
    pub clarity: f32,
    pub dehaze: f32,

    // 5-point RGB tone curve (y values at x = 0.0, 0.25, 0.5, 0.75, 1.0)
    pub tone_curve: [f32; 5],

    // 90-degree clockwise rotations (0..=3)
    pub rotation_quarter_turns: u8,

    // Normalized non-destructive crop in rotated image coordinates
    pub crop: CropRect,

    // Non-destructive privacy redaction / anonymization regions (mosaic / blur / blackout)
    pub redactions: Vec<RedactRegion>,
}

impl Default for EditSettings {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            density: 0.0,
            sharpness: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
            tone_curve: DEFAULT_TONE_CURVE,
            rotation_quarter_turns: 0,
            crop: CropRect::default(),
            redactions: Vec::new(),
        }
    }
}

impl EditSettings {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    pub fn has_tone_curve(&self) -> bool {
        self.tone_curve
            .iter()
            .zip(DEFAULT_TONE_CURVE.iter())
            .any(|(a, b)| (a - b).abs() > 1e-3)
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

    #[allow(dead_code)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeMode {
    Waveform,
    Parade,
    Histogram,
}

/// 64-bin RGB histogram computed from rendered BGRA8 output.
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

/// Render an authentic RGB Waveform or RGB Parade scope into a BGRA8 image buffer
/// (matching the bottom-left Wave / Parade scope in Aagedal Photo Agent).
pub fn render_scope_bgra8(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    mode: ScopeMode,
    scope_w: u32,
    scope_h: u32,
) -> Vec<u8> {
    let sw = scope_w as usize;
    let sh = scope_h as usize;
    let mut accum_r = vec![0u32; sw * sh];
    let mut accum_g = vec![0u32; sw * sh];
    let mut accum_b = vec![0u32; sw * sh];

    if src_w > 0 && src_h > 0 && src_bgra.len() >= (src_w as usize * src_h as usize * 4) {
        let step_x = ((src_w as usize) / sw).max(1);
        let step_y = ((src_h as usize) / 140).max(1);

        match mode {
            ScopeMode::Waveform => {
                for sy in (0..src_h as usize).step_by(step_y) {
                    let row_off = sy * src_w as usize * 4;
                    for sx in (0..src_w as usize).step_by(step_x) {
                        let idx = row_off + sx * 4;
                        let b = src_bgra[idx] as usize;
                        let g = src_bgra[idx + 1] as usize;
                        let r = src_bgra[idx + 2] as usize;

                        let dx = (sx * sw) / (src_w as usize);
                        let dx = dx.min(sw - 1);
                        let yr = sh - 1 - (r * (sh - 1)) / 255;
                        let yg = sh - 1 - (g * (sh - 1)) / 255;
                        let yb = sh - 1 - (b * (sh - 1)) / 255;

                        accum_r[yr * sw + dx] += 1;
                        accum_g[yg * sw + dx] += 1;
                        accum_b[yb * sw + dx] += 1;
                    }
                }
            }
            ScopeMode::Parade => {
                let third = (sw / 3).max(1);
                for sy in (0..src_h as usize).step_by(step_y) {
                    let row_off = sy * src_w as usize * 4;
                    for sx in (0..src_w as usize).step_by(step_x) {
                        let idx = row_off + sx * 4;
                        let b = src_bgra[idx] as usize;
                        let g = src_bgra[idx + 1] as usize;
                        let r = src_bgra[idx + 2] as usize;

                        let col = ((sx * third) / (src_w as usize)).min(third - 1);
                        let yr = sh - 1 - (r * (sh - 1)) / 255;
                        let yg = sh - 1 - (g * (sh - 1)) / 255;
                        let yb = sh - 1 - (b * (sh - 1)) / 255;

                        accum_r[yr * sw + col] += 1;
                        accum_g[yg * sw + (third + col).min(sw - 1)] += 1;
                        accum_b[yb * sw + (2 * third + col).min(sw - 1)] += 1;
                    }
                }
            }
            ScopeMode::Histogram => {
                let hist = Histogram::from_bgra8(src_bgra);
                for dx in 0..sw {
                    let bin = ((dx * 64) / sw).min(63);
                    let rh = (hist.bins_r[bin] * (sh - 1) as f32) as usize;
                    let gh = (hist.bins_g[bin] * (sh - 1) as f32) as usize;
                    let bh = (hist.bins_b[bin] * (sh - 1) as f32) as usize;
                    for y in (sh - 1 - rh)..sh {
                        accum_r[y * sw + dx] = 8;
                    }
                    for y in (sh - 1 - gh)..sh {
                        accum_g[y * sw + dx] = 8;
                    }
                    for y in (sh - 1 - bh)..sh {
                        accum_b[y * sw + dx] = 8;
                    }
                }
            }
        }
    }

    let mut out = vec![0u8; sw * sh * 4];
    for y in 0..sh {
        let is_graticule = y == 0 || y == sh / 4 || y == sh / 2 || y == (3 * sh) / 4 || y == sh - 1;
        for x in 0..sw {
            let i = y * sw + x;
            let o = i * 4;

            let map_gain = |c: u32| -> u8 {
                if c == 0 {
                    0
                } else {
                    let v = ((c as f32).sqrt() * 68.0).min(255.0);
                    v as u8
                }
            };

            let r = map_gain(accum_r[i]);
            let g = map_gain(accum_g[i]);
            let b = map_gain(accum_b[i]);

            let bg = if is_graticule { 30u8 } else { 14u8 };
            out[o] = b.max(bg);
            out[o + 1] = g.max(bg);
            out[o + 2] = r.max(bg);
            out[o + 3] = 255;
        }
    }

    out
}

/// Linear-light floating-point RGB image buffer (`[r, g, b, r, g, b, ...]`).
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

    pub fn rotated_quarter_turns(&self, turns: u8) -> Self {
        let w = self.width as usize;
        let h = self.height as usize;
        match turns % 4 {
            0 => self.clone(),
            1 => {
                // 90° clockwise
                let mut out = vec![0.0f32; w * h * 3];
                for y in 0..h {
                    for x in 0..w {
                        let src = (y * w + x) * 3;
                        let nx = h - 1 - y;
                        let ny = x;
                        let dst = (ny * h + nx) * 3;
                        out[dst..dst + 3].copy_from_slice(&self.pixels[src..src + 3]);
                    }
                }
                Self::new(self.height, self.width, out)
            }
            2 => {
                // 180°
                let mut out = vec![0.0f32; w * h * 3];
                for y in 0..h {
                    for x in 0..w {
                        let src = (y * w + x) * 3;
                        let nx = w - 1 - x;
                        let ny = h - 1 - y;
                        let dst = (ny * w + nx) * 3;
                        out[dst..dst + 3].copy_from_slice(&self.pixels[src..src + 3]);
                    }
                }
                Self::new(self.width, self.height, out)
            }
            _ => {
                // 270° clockwise
                let mut out = vec![0.0f32; w * h * 3];
                for y in 0..h {
                    for x in 0..w {
                        let src = (y * w + x) * 3;
                        let nx = y;
                        let ny = w - 1 - x;
                        let dst = (ny * h + nx) * 3;
                        out[dst..dst + 3].copy_from_slice(&self.pixels[src..src + 3]);
                    }
                }
                Self::new(self.height, self.width, out)
            }
        }
    }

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

    /// Crop this linear image to a normalized `CropRect`.
    pub fn cropped(&self, rect: CropRect) -> Self {
        let r = rect.sanitized();
        if r.is_full() || self.width < 2 || self.height < 2 {
            return self.clone();
        }
        let x0 = ((r.x * self.width as f32).round() as usize).min(self.width as usize - 1);
        let y0 = ((r.y * self.height as f32).round() as usize).min(self.height as usize - 1);
        let cw = ((r.w * self.width as f32).round() as usize)
            .max(1)
            .min(self.width as usize - x0);
        let ch = ((r.h * self.height as f32).round() as usize)
            .max(1)
            .min(self.height as usize - y0);

        let src_w = self.width as usize;
        let mut out = vec![0.0f32; cw * ch * 3];
        for dy in 0..ch {
            let src_off = ((y0 + dy) * src_w + x0) * 3;
            let dst_off = dy * cw * 3;
            out[dst_off..dst_off + cw * 3]
                .copy_from_slice(&self.pixels[src_off..src_off + cw * 3]);
        }
        Self::new(cw as u32, ch as u32, out)
    }

    /// Analyze linear-light luminance percentiles to compute balanced Auto Tone adjustments
    /// while preserving existing geometry (rotation & crop) and white balance.
    pub fn compute_auto_tone(&self, base: EditSettings) -> EditSettings {
        let total = (self.width as usize) * (self.height as usize);
        if total == 0 {
            return base;
        }
        let step = (total / 8192).max(1);
        let mut lumas = Vec::with_capacity(total / step + 1);
        for i in (0..total).step_by(step) {
            let o = i * 3;
            let l = (0.2126 * self.pixels[o]
                + 0.7152 * self.pixels[o + 1]
                + 0.0722 * self.pixels[o + 2])
                .max(0.0);
            lumas.push(l);
        }
        lumas.sort_by(|a, b| a.total_cmp(b));
        let pct = |p: f32| -> f32 {
            let idx = ((lumas.len() - 1) as f32 * p).round() as usize;
            lumas[idx.min(lumas.len() - 1)]
        };

        let p02 = pct(0.02);
        let p50 = pct(0.50).max(1e-4);
        let p98 = pct(0.98).max(1e-4);

        // Target middle-gray median around ~0.18 linear without blowing p98 past ~0.92
        let desired_exp = (0.18 / p50).log2().clamp(-1.8, 1.8);
        let max_safe_exp = (0.92 / p98).log2().clamp(-2.0, 2.0);
        let exposure = ((desired_exp.min(max_safe_exp + 0.35)) * 100.0).round() / 100.0;

        let exp_mult = 2.0f32.powf(exposure);
        let adj_p02 = p02 * exp_mult;
        let adj_p98 = p98 * exp_mult;

        let highlights = if adj_p98 > 0.86 {
            (-((adj_p98 - 0.82) * 110.0)).clamp(-60.0, 0.0).round()
        } else {
            0.0
        };
        let shadows = if adj_p02 < 0.025 && (p50 * exp_mult) < 0.16 {
            20.0
        } else {
            10.0
        };
        let whites = if adj_p98 < 0.72 {
            ((0.82 - adj_p98) * 75.0).clamp(0.0, 35.0).round()
        } else {
            0.0
        };
        let blacks = if adj_p02 > 0.04 {
            (-((adj_p02 - 0.02) * 280.0)).clamp(-40.0, 0.0).round()
        } else {
            0.0
        };
        let contrast = if (adj_p98 - adj_p02) < 0.55 { 14.0 } else { 8.0 };

        EditSettings {
            exposure,
            contrast,
            highlights,
            shadows,
            whites,
            blacks,
            vibrance: if base.vibrance.abs() < 0.5 {
                10.0
            } else {
                base.vibrance
            },
            ..base
        }
    }

    /// Render the linear image with `EditSettings` (including rotation + crop + redactions) into `(width, height, bgra8)`.
    pub fn render_bgra8_rotated(&self, settings: &EditSettings) -> (u32, u32, Vec<u8>) {
        let mut working_owned = None;
        if settings.rotation_quarter_turns % 4 != 0 {
            working_owned = Some(self.rotated_quarter_turns(settings.rotation_quarter_turns));
        }
        let cropped = !settings.crop.is_full();
        if cropped {
            let src = working_owned.as_ref().unwrap_or(self);
            working_owned = Some(src.cropped(settings.crop));
        }
        if let Some(img) = working_owned {
            let mut clean = settings.clone();
            clean.rotation_quarter_turns = 0;
            if cropped {
                clean.redactions = settings
                    .redactions
                    .iter()
                    .filter_map(|r| r.project_into_crop(settings.crop))
                    .collect();
                clean.crop = CropRect::default();
            }
            return (img.width, img.height, img.render_bgra8(&clean));
        }
        (self.width, self.height, self.render_bgra8(settings))
    }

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
                    let mut sr = linear_to_srgb_fast(r, lut);
                    let mut sg = linear_to_srgb_fast(g, lut);
                    let mut sb = linear_to_srgb_fast(b, lut);
                    if params.has_curve {
                        sr = params.curve_lut[sr as usize];
                        sg = params.curve_lut[sg as usize];
                        sb = params.curve_lut[sb as usize];
                    }
                    dst[0] = sb;
                    dst[1] = sg;
                    dst[2] = sr;
                    dst[3] = 255;
                }
            });

        if settings.sharpness > 0.5 || settings.clarity.abs() > 0.5 {
            apply_detail_pass_bgra(
                &mut bgra,
                self.width as usize,
                self.height as usize,
                settings.sharpness,
                settings.clarity,
            );
        }

        if !settings.redactions.is_empty() {
            apply_redactions_bgra(
                &mut bgra,
                self.width as usize,
                self.height as usize,
                &settings.redactions,
            );
        }

        bgra
    }

    pub fn render_rgb8_rotated(&self, settings: &EditSettings) -> (u32, u32, Vec<u8>) {
        let mut working_owned = None;
        if settings.rotation_quarter_turns % 4 != 0 {
            working_owned = Some(self.rotated_quarter_turns(settings.rotation_quarter_turns));
        }
        let cropped = !settings.crop.is_full();
        if cropped {
            let src = working_owned.as_ref().unwrap_or(self);
            working_owned = Some(src.cropped(settings.crop));
        }
        if let Some(img) = working_owned {
            let mut clean = settings.clone();
            clean.rotation_quarter_turns = 0;
            if cropped {
                clean.redactions = settings
                    .redactions
                    .iter()
                    .filter_map(|r| r.project_into_crop(settings.crop))
                    .collect();
                clean.crop = CropRect::default();
            }
            return (img.width, img.height, img.render_rgb8(&clean));
        }
        (self.width, self.height, self.render_rgb8(settings))
    }

    pub fn render_rgb8(&self, settings: &EditSettings) -> Vec<u8> {
        let bgra = self.render_bgra8(settings);
        let pixel_count = (self.width as usize) * (self.height as usize);
        let mut rgb = vec![0u8; pixel_count * 3];
        for (dst, src) in rgb.chunks_exact_mut(3).zip(bgra.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
        }
        rgb
    }
}

/// Apply non-destructive privacy redactions (Mosaic pixelation, multi-pass Blur, or Blackout)
/// directly onto the rendered BGRA8 image buffer.
fn apply_redactions_bgra(bgra: &mut [u8], w: usize, h: usize, redactions: &[RedactRegion]) {
    if w < 2 || h < 2 {
        return;
    }
    let stride = w * 4;

    for raw_region in redactions {
        let reg = raw_region.sanitized();
        let x0 = ((reg.x * w as f32).floor() as usize).min(w - 1);
        let y0 = ((reg.y * h as f32).floor() as usize).min(h - 1);
        let x1 = (((reg.x + reg.w) * w as f32).ceil() as usize)
            .max(x0 + 1)
            .min(w);
        let y1 = (((reg.y + reg.h) * h as f32).ceil() as usize)
            .max(y0 + 1)
            .min(h);
        let rw = x1 - x0;
        let rh = y1 - y0;
        let min_dim = rw.min(rh);

        match reg.style {
            RedactStyle::Blackout => {
                for y in y0..y1 {
                    let row = y * stride;
                    for x in x0..x1 {
                        let o = row + x * 4;
                        bgra[o] = 14;
                        bgra[o + 1] = 12;
                        bgra[o + 2] = 12;
                        bgra[o + 3] = 255;
                    }
                }
            }
            RedactStyle::Mosaic => {
                let block = (min_dim / 9).clamp(4, 40);
                let mut by = y0;
                while by < y1 {
                    let by_end = (by + block).min(y1);
                    let mut bx = x0;
                    while bx < x1 {
                        let bx_end = (bx + block).min(x1);
                        let mut sum_b = 0u64;
                        let mut sum_g = 0u64;
                        let mut sum_r = 0u64;
                        let mut cnt = 0u64;
                        for y in by..by_end {
                            let row = y * stride;
                            for x in bx..bx_end {
                                let o = row + x * 4;
                                sum_b += bgra[o] as u64;
                                sum_g += bgra[o + 1] as u64;
                                sum_r += bgra[o + 2] as u64;
                                cnt += 1;
                            }
                        }
                        if cnt > 0 {
                            let ab = (sum_b / cnt) as u8;
                            let ag = (sum_g / cnt) as u8;
                            let ar = (sum_r / cnt) as u8;
                            for y in by..by_end {
                                let row = y * stride;
                                for x in bx..bx_end {
                                    let o = row + x * 4;
                                    bgra[o] = ab;
                                    bgra[o + 1] = ag;
                                    bgra[o + 2] = ar;
                                }
                            }
                        }
                        bx = bx_end;
                    }
                    by = by_end;
                }
            }
            RedactStyle::Blur => {
                // 3-pass separable box blur over the region (smooth Gaussian approximation)
                let radius = (min_dim / 12).clamp(3, 28);
                let mut patch = vec![0u8; rw * rh * 4];
                for y in 0..rh {
                    let src_off = (y0 + y) * stride + x0 * 4;
                    let dst_off = y * rw * 4;
                    patch[dst_off..dst_off + rw * 4]
                        .copy_from_slice(&bgra[src_off..src_off + rw * 4]);
                }
                let mut tmp = vec![0u8; rw * rh * 4];

                for _ in 0..3 {
                    // Horizontal pass
                    for y in 0..rh {
                        let row = y * rw * 4;
                        for x in 0..rw {
                            let lx = x.saturating_sub(radius);
                            let rx = (x + radius + 1).min(rw);
                            let cnt = (rx - lx) as u32;
                            let (mut sb, mut sg, mut sr) = (0u32, 0u32, 0u32);
                            for sx in lx..rx {
                                let o = row + sx * 4;
                                sb += patch[o] as u32;
                                sg += patch[o + 1] as u32;
                                sr += patch[o + 2] as u32;
                            }
                            let dst = row + x * 4;
                            tmp[dst] = (sb / cnt) as u8;
                            tmp[dst + 1] = (sg / cnt) as u8;
                            tmp[dst + 2] = (sr / cnt) as u8;
                            tmp[dst + 3] = 255;
                        }
                    }
                    // Vertical pass
                    for y in 0..rh {
                        let ty = y.saturating_sub(radius);
                        let by = (y + radius + 1).min(rh);
                        let cnt = (by - ty) as u32;
                        for x in 0..rw {
                            let (mut sb, mut sg, mut sr) = (0u32, 0u32, 0u32);
                            for sy in ty..by {
                                let o = (sy * rw + x) * 4;
                                sb += tmp[o] as u32;
                                sg += tmp[o + 1] as u32;
                                sr += tmp[o + 2] as u32;
                            }
                            let dst = (y * rw + x) * 4;
                            patch[dst] = (sb / cnt) as u8;
                            patch[dst + 1] = (sg / cnt) as u8;
                            patch[dst + 2] = (sr / cnt) as u8;
                            patch[dst + 3] = 255;
                        }
                    }
                }

                for y in 0..rh {
                    let dst_off = (y0 + y) * stride + x0 * 4;
                    let src_off = y * rw * 4;
                    bgra[dst_off..dst_off + rw * 4]
                        .copy_from_slice(&patch[src_off..src_off + rw * 4]);
                }
            }
        }
    }
}

/// Fast 3x3 unsharp mask (sharpness) and local midtone micro-contrast (clarity) pass in BGRA8.
fn apply_detail_pass_bgra(bgra: &mut [u8], w: usize, h: usize, sharpness: f32, clarity: f32) {
    if w < 3 || h < 3 {
        return;
    }
    let src = bgra.to_vec();
    let sharp_amount = (sharpness / 100.0) * 1.1;
    let clarity_amount = (clarity / 100.0) * 0.45;
    let stride = w * 4;

    bgra.par_chunks_mut(stride)
        .enumerate()
        .for_each(|(y, row)| {
            if y == 0 || y + 1 >= h {
                return;
            }
            let r_prev = (y - 1) * stride;
            let r_curr = y * stride;
            let r_next = (y + 1) * stride;
            for x in 1..(w - 1) {
                let c = x * 4;
                for ch in 0..3 {
                    let center = src[r_curr + c + ch] as f32;
                    let avg = (src[r_prev + c - 4 + ch] as f32
                        + src[r_prev + c + ch] as f32
                        + src[r_prev + c + 4 + ch] as f32
                        + src[r_curr + c - 4 + ch] as f32
                        + src[r_curr + c + 4 + ch] as f32
                        + src[r_next + c - 4 + ch] as f32
                        + src[r_next + c + ch] as f32
                        + src[r_next + c + 4 + ch] as f32)
                        * 0.125;

                    let detail = center - avg;
                    // Clarity focuses on midtones (`4 * t * (1 - t)`)
                    let t = center / 255.0;
                    let mid_w = 4.0 * t * (1.0 - t);
                    let adjusted = center + detail * (sharp_amount + clarity_amount * mid_w);
                    row[c + ch] = adjusted.round().clamp(0.0, 255.0) as u8;
                }
            }
        });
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
    whites: f32,
    blacks: f32,
    dehaze: f32,
    sat_factor: f32,
    vibrance: f32,
    density: f32,
    apply_tone: bool,
    apply_color: bool,
    is_identity: bool,
    has_curve: bool,
    curve_lut: [u8; 256],
}

impl PrecomputedParams {
    fn from_settings(s: &EditSettings) -> Self {
        let exposure_mult = 2.0f32.powf(s.exposure);

        let temp = s.temperature / 100.0;
        let tint = s.tint / 100.0;
        let wb_r = (1.0 + temp * 0.35 + tint * 0.15).max(0.2);
        let wb_g = (1.0 - tint * 0.25).max(0.2);
        let wb_b = (1.0 - temp * 0.35 + tint * 0.15).max(0.2);
        let wb_luma = 0.2126 * wb_r + 0.7152 * wb_g + 0.0722 * wb_b;

        let dehaze = s.dehaze / 100.0;
        let contrast_factor = 1.0 + (s.contrast / 100.0) * 0.85 + dehaze * 0.28;
        let highlights = s.highlights / 100.0;
        let shadows = s.shadows / 100.0;
        let whites = s.whites / 100.0;
        let blacks = s.blacks / 100.0;
        let sat_factor = 1.0 + (s.saturation / 100.0) + dehaze * 0.18;
        let vibrance = s.vibrance / 100.0;
        let density = s.density / 100.0;

        let has_curve = s.has_tone_curve();
        let curve_lut = build_tone_curve_lut(&s.tone_curve);

        Self {
            exposure_mult,
            wb_r: wb_r / wb_luma,
            wb_g: wb_g / wb_luma,
            wb_b: wb_b / wb_luma,
            contrast_factor,
            highlights,
            shadows,
            whites,
            blacks,
            dehaze,
            sat_factor,
            vibrance,
            density,
            apply_tone: s.contrast != 0.0
                || s.highlights != 0.0
                || s.shadows != 0.0
                || s.whites != 0.0
                || s.blacks != 0.0
                || s.dehaze != 0.0,
            apply_color: s.saturation != 0.0
                || s.vibrance != 0.0
                || s.density != 0.0
                || s.dehaze != 0.0,
            is_identity: s.is_identity(),
            has_curve,
            curve_lut,
        }
    }
}

fn build_tone_curve_lut(points: &[f32; 5]) -> [u8; 256] {
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let x = i as f32 / 255.0;
        let seg_f = (x * 4.0).clamp(0.0, 3.9999);
        let seg = seg_f as usize;
        let t = seg_f - seg as f32;

        // Smooth Hermite / Catmull-Rom interpolation across the 5 control points
        let p0 = points[seg.saturating_sub(1)];
        let p1 = points[seg];
        let p2 = points[(seg + 1).min(4)];
        let p3 = points[(seg + 2).min(4)];

        let t2 = t * t;
        let t3 = t2 * t;
        let y = 0.5
            * ((2.0 * p1)
                + (-p0 + p2) * t
                + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
        *slot = (y.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    lut
}

#[inline(always)]
fn process_pixel(r: f32, g: f32, b: f32, p: &PrecomputedParams) -> (f32, f32, f32) {
    // 1. Exposure & White Balance in linear light
    let mut r = (r * p.exposure_mult * p.wb_r).max(0.0);
    let mut g = (g * p.exposure_mult * p.wb_g).max(0.0);
    let mut b = (b * p.exposure_mult * p.wb_b).max(0.0);

    // 2. Tone shaping (Blacks / Shadows / Highlights / Whites / Dehaze / Contrast)
    if p.apply_tone {
        // Dehaze subtracts a small atmospheric black pedestal before contrast
        if p.dehaze != 0.0 {
            let offset = p.dehaze * 0.045;
            r = (r - offset).max(0.0);
            g = (g - offset).max(0.0);
            b = (b - offset).max(0.0);
        }

        let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-6);
        let mut target_luma = luma;

        // Blacks: affects deepest shadows (< 0.12 linear)
        if p.blacks != 0.0 {
            let blk_w = (1.0 - (luma / 0.14).min(1.0)).powi(2);
            target_luma = (target_luma + p.blacks * 0.06 * blk_w).max(1e-6);
        }

        // Shadows: smooth weight strongest in dark tones (< 0.35 linear)
        if p.shadows != 0.0 {
            let shadow_w = (1.0 - (luma / 0.35).min(1.0)).powi(2);
            target_luma *= 2.0f32.powf(p.shadows * 1.4 * shadow_w);
        }

        // Highlights: smooth weight strongest in bright tones (> 0.20 linear)
        if p.highlights != 0.0 {
            let hi_t = ((luma - 0.20) / 0.80).clamp(0.0, 1.5);
            let hi_w = hi_t * hi_t / (1.0 + hi_t * hi_t);
            target_luma *= 2.0f32.powf(p.highlights * 1.5 * hi_w);
        }

        // Whites: pushes upper highlight ceiling (> 0.55 linear)
        if p.whites != 0.0 {
            let w_t = ((luma - 0.50) / 0.50).clamp(0.0, 1.5);
            target_luma *= 2.0f32.powf(p.whites * 0.9 * w_t * w_t);
        }

        // Contrast around 18% middle gray
        if (p.contrast_factor - 1.0).abs() > 1e-4 {
            const PIVOT: f32 = 0.18;
            target_luma = PIVOT * (target_luma / PIVOT).max(1e-6).powf(p.contrast_factor);
        }

        let ratio = (target_luma / luma).clamp(0.0, 16.0);
        r *= ratio;
        g *= ratio;
        b *= ratio;
    }

    if !p.is_identity && (r > 0.96 || g > 0.96 || b > 0.96) {
        r = soft_clip(r);
        g = soft_clip(g);
        b = soft_clip(b);
    }

    // 3. Saturation, Vibrance & Color Density
    if p.apply_color {
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = if max_c > 1e-5 {
            (max_c - min_c) / max_c
        } else {
            0.0
        };

        let vib_boost = p.vibrance * (1.0 - chroma);
        let sat = (p.sat_factor + vib_boost).max(0.0);

        r = (luma + (r - luma) * sat).max(0.0);
        g = (luma + (g - luma) * sat).max(0.0);
        b = (luma + (b - luma) * sat).max(0.0);

        // Density: darkens richly saturated colors subtly for a filmic look
        if p.density != 0.0 {
            let dens_mult = (1.0 - p.density * 0.28 * chroma).clamp(0.4, 1.6);
            r *= dens_mult;
            g *= dens_mult;
            b *= dens_mult;
        }
    }

    (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
}

#[inline(always)]
fn soft_clip(x: f32) -> f32 {
    if x <= 0.96 {
        x
    } else {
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
            *slot = (linear_to_srgb_exact(lin) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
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
        assert!((bgra[0] as i32 - 20).abs() <= 2);
        assert!((bgra[1] as i32 - 100).abs() <= 2);
        assert!((bgra[2] as i32 - 240).abs() <= 2);
        assert_eq!(bgra[3], 255);
    }

    #[test]
    fn exposure_and_tone_curve_modify_output() {
        let lin = LinearImage::new(1, 1, vec![0.18, 0.18, 0.18]);
        let base = lin.render_rgb8(&EditSettings::default());
        let boosted = lin.render_rgb8(&EditSettings {
            exposure: 1.0,
            ..Default::default()
        });
        assert!(boosted[0] > base[0] + 30);

        let curved = lin.render_rgb8(&EditSettings {
            tone_curve: [0.0, 0.35, 0.65, 0.85, 1.0],
            ..Default::default()
        });
        assert!(curved[0] > base[0] + 15);
    }

    #[test]
    fn scope_renderer_produces_valid_bgra() {
        let src = vec![80u8, 140, 220, 255].repeat(64 * 64);
        let wave = render_scope_bgra8(&src, 64, 64, ScopeMode::Waveform, 180, 100);
        assert_eq!(wave.len(), 180 * 100 * 4);
        let parade = render_scope_bgra8(&src, 64, 64, ScopeMode::Parade, 180, 100);
        assert_eq!(parade.len(), 180 * 100 * 4);
    }

    #[test]
    fn crop_and_auto_tone_work_non_destructively() {
        let lin = LinearImage::new(100, 50, vec![0.05; 100 * 50 * 3]);
        let crop = CropRect::centered_for_aspect(100, 50, 1.0);
        assert!((crop.w - 0.5).abs() < 1e-3);
        assert!((crop.x - 0.25).abs() < 1e-3);

        let settings = EditSettings {
            crop,
            ..Default::default()
        };
        let (cw, ch, buf) = lin.render_rgb8_rotated(&settings);
        assert_eq!(cw, 50);
        assert_eq!(ch, 50);
        assert_eq!(buf.len(), 50 * 50 * 3);

        let auto = lin.compute_auto_tone(settings);
        assert!(auto.exposure > 0.5, "dark image should lift exposure");
        assert_eq!(auto.crop, crop, "auto tone preserves crop");
    }

    #[test]
    fn redaction_regions_render_and_serialize_roundtrip() {
        let mut pixels = vec![0.5f32; 40 * 40 * 3];
        // Put high-contrast stripe in top-left corner
        for y in 0..20 {
            for x in 0..20 {
                let v = if (x + y) % 2 == 0 { 0.9 } else { 0.05 };
                let o = (y * 40 + x) * 3;
                pixels[o] = v;
                pixels[o + 1] = v;
                pixels[o + 2] = v;
            }
        }
        let lin = LinearImage::new(40, 40, pixels);

        let regions = vec![
            RedactRegion {
                x: 0.0,
                y: 0.0,
                w: 0.5,
                h: 0.5,
                style: RedactStyle::Blackout,
            },
            RedactRegion {
                x: 0.5,
                y: 0.5,
                w: 0.5,
                h: 0.5,
                style: RedactStyle::Mosaic,
            },
        ];
        let serialized = RedactRegion::serialize_list(&regions);
        let parsed = RedactRegion::parse_list(&serialized);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].style, RedactStyle::Blackout);
        assert_eq!(parsed[1].style, RedactStyle::Mosaic);

        let bgra = lin.render_bgra8(&EditSettings {
            redactions: regions,
            ..Default::default()
        });
        // Top-left blackout pixel should be dark
        assert!(bgra[0] <= 20 && bgra[1] <= 20 && bgra[2] <= 20);
    }
}
