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

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => tr!("Full"),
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
    #[allow(dead_code)]
    pub const ALL: [RedactStyle; 3] = [Self::Mosaic, Self::Blur, Self::Blackout];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Mosaic => tr!("Mosaic"),
            Self::Blur => tr!("Blur"),
            Self::Blackout => tr!("Blackout"),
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

    #[allow(dead_code)]
    pub fn next(self) -> Self {
        match self {
            Self::Mosaic => Self::Blur,
            Self::Blur => Self::Blackout,
            Self::Blackout => Self::Mosaic,
        }
    }
}

/// Cell geometry for Mosaic redaction anonymization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MosaicShape {
    #[default]
    Square,
    Hexagon,
    Triangle,
}

impl MosaicShape {
    #[allow(dead_code)]
    pub const ALL: [MosaicShape; 3] = [Self::Square, Self::Hexagon, Self::Triangle];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Square => tr!("Square"),
            Self::Hexagon => tr!("Hexagon"),
            Self::Triangle => tr!("Triangle"),
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Square => "square",
            Self::Hexagon => "hex",
            Self::Triangle => "tri",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "hex" | "hexagon" => Self::Hexagon,
            "tri" | "triangle" => Self::Triangle,
            _ => Self::Square,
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
    /// Anonymization strength (`0.15..=1.0`, enforcing a safe minimum-strength floor).
    pub strength: f32,
    /// Mosaic cell geometry (`Square`, `Hexagon`, `Triangle`).
    pub mosaic_shape: MosaicShape,
    /// Optional post-mosaic softening blur pass.
    pub blur_after_mosaic: bool,
    /// Optional desaturation inside the anonymized region.
    pub desaturate: bool,
    /// Deterministic cell/color jitter (`0.0..=1.0`) using `seed`.
    pub color_noise: f32,
    /// Deterministic RNG seed for cell/color noise.
    pub seed: u32,
}

impl Default for RedactRegion {
    fn default() -> Self {
        Self {
            x: 0.35,
            y: 0.35,
            w: 0.2,
            h: 0.2,
            style: RedactStyle::Mosaic,
            strength: 0.75,
            mosaic_shape: MosaicShape::Square,
            blur_after_mosaic: false,
            desaturate: false,
            color_noise: 0.0,
            seed: 1,
        }
    }
}

impl RedactRegion {
    pub fn sanitized(self) -> Self {
        let x = self.x.clamp(0.0, 0.98);
        let y = self.y.clamp(0.0, 0.98);
        let w = self.w.clamp(0.02, 1.0 - x);
        let h = self.h.clamp(0.02, 1.0 - y);
        let strength = if self.strength.is_finite() {
            self.strength.clamp(0.15, 1.0)
        } else {
            0.75
        };
        let color_noise = if self.color_noise.is_finite() {
            self.color_noise.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            x,
            y,
            w,
            h,
            style: self.style,
            strength,
            mosaic_shape: self.mosaic_shape,
            blur_after_mosaic: self.blur_after_mosaic,
            desaturate: self.desaturate,
            color_noise,
            seed: self.seed,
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
            ..self.sanitized()
        })
    }

    pub fn serialize_list(list: &[Self]) -> String {
        list.iter()
            .map(|r| {
                let s = r.sanitized();
                let mut base = format!(
                    "{}:{:.4},{:.4},{:.4},{:.4}",
                    s.style.code(),
                    s.x,
                    s.y,
                    s.w,
                    s.h
                );
                let mut extras: Vec<String> = Vec::new();
                if (s.strength - 0.75).abs() > 0.01 {
                    extras.push(format!("str={:.2}", s.strength));
                }
                if s.mosaic_shape != MosaicShape::Square {
                    extras.push(format!("shape={}", s.mosaic_shape.code()));
                }
                if s.blur_after_mosaic {
                    extras.push("bam=1".to_string());
                }
                if s.desaturate {
                    extras.push("desat=1".to_string());
                }
                if s.color_noise > 0.01 {
                    extras.push(format!("noise={:.2}", s.color_noise));
                }
                if s.seed != 1 {
                    extras.push(format!("seed={}", s.seed));
                }
                if !extras.is_empty() {
                    base.push('|');
                    base.push_str(&extras.join(","));
                }
                base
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
            let Some((style_str, rest)) = trimmed.split_once(':') else {
                continue;
            };
            let (coords_str, extras_opt) = match rest.split_once('|') {
                Some((c, e)) => (c, Some(e)),
                None => (rest, None),
            };
            let nums: Vec<f32> = coords_str
                .split(',')
                .filter_map(|p| p.trim().parse::<f32>().ok())
                .collect();
            if nums.len() == 4 {
                let mut region = Self {
                    x: nums[0],
                    y: nums[1],
                    w: nums[2],
                    h: nums[3],
                    style: RedactStyle::from_code(style_str),
                    ..Self::default()
                };
                if let Some(extras) = extras_opt {
                    for kv in extras.split(',') {
                        if let Some((k, v)) = kv.split_once('=') {
                            match k.trim() {
                                "str" => {
                                    if let Ok(val) = v.trim().parse::<f32>() {
                                        region.strength = val;
                                    }
                                }
                                "shape" => region.mosaic_shape = MosaicShape::from_code(v),
                                "bam" => region.blur_after_mosaic = v.trim() == "1" || v.trim() == "true",
                                "desat" => region.desaturate = v.trim() == "1" || v.trim() == "true",
                                "noise" => {
                                    if let Ok(val) = v.trim().parse::<f32>() {
                                        region.color_noise = val;
                                    }
                                }
                                "seed" => {
                                    if let Ok(val) = v.trim().parse::<u32>() {
                                        region.seed = val;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                out.push(region.sanitized());
            }
        }
        out
    }
}

/// Kind of local adjustment / anonymizer / LUT / extra global layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MaskKind {
    #[default]
    Brush,
    Radial,
    Linear,
    Box,
    /// SAM2 / AI Subject, Sky, Person, or interactive Point-Prompt mask (combinable with Brush dabs).
    AiMask,
    /// Full-frame extra global adjustment layer (reorderable with local masks & LUTs).
    Global,
    /// External Adobe `.cube` 3D / 1D color grading LUT layer.
    Lut,
}

impl MaskKind {
    pub fn default_prefix(self) -> &'static str {
        match self {
            Self::Brush => "Brush",
            Self::Radial => "Radial",
            Self::Linear => "Linear",
            Self::Box => "Box",
            Self::AiMask => "AI Mask",
            Self::Global => "Global",
            Self::Lut => "LUT",
        }
    }

    /// The kind's name in the UI, translated. [`default_prefix`](Self::default_prefix)
    /// stays English: it names new layers, and names are saved with the edit.
    pub fn localized_label(self) -> &'static str {
        match self {
            Self::Brush => tr!("Brush"),
            Self::Radial => tr!("Radial"),
            Self::Linear => tr!("Linear"),
            Self::Box => tr!("Box"),
            Self::AiMask => tr!("AI Mask"),
            Self::Global => tr!("Global"),
            Self::Lut => "LUT",
        }
    }
}

/// Parsed Adobe `.cube` 3D or 1D color grading LUT.
#[derive(Debug, Clone)]
pub struct CubeLut {
    pub title: String,
    pub is_3d: bool,
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    /// RGB triplets in `[0.0, 1.0]`. For 3D LUTs, R varies fastest (`idx = (b * size + g) * size + r`).
    pub table: Vec<[f32; 3]>,
}

impl CubeLut {
    /// Parse an Adobe `.cube` LUT file from text (supports 3D and 1D tables, `DOMAIN_MIN`/`DOMAIN_MAX`, comments).
    pub fn parse_str(text: &str) -> Result<Self, String> {
        let mut title = String::new();
        let mut size_3d: Option<usize> = None;
        let mut size_1d: Option<usize> = None;
        let mut domain_min = [0.0f32; 3];
        let mut domain_max = [1.0f32; 3];
        let mut table: Vec<[f32; 3]> = Vec::new();

        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("TITLE") {
                title = rest.trim().trim_matches('"').to_string();
                continue;
            }
            if let Some(rest) = line.strip_prefix("LUT_3D_SIZE") {
                let n: usize = rest
                    .trim()
                    .parse()
                    .map_err(|_| format!("invalid LUT_3D_SIZE: {rest}"))?;
                if !(2..=129).contains(&n) {
                    return Err(format!("LUT_3D_SIZE out of range (2..=129): {n}"));
                }
                size_3d = Some(n);
                table.reserve(n * n * n);
                continue;
            }
            if let Some(rest) = line.strip_prefix("LUT_1D_SIZE") {
                let n: usize = rest
                    .trim()
                    .parse()
                    .map_err(|_| format!("invalid LUT_1D_SIZE: {rest}"))?;
                if !(2..=65536).contains(&n) {
                    return Err(format!("LUT_1D_SIZE out of range: {n}"));
                }
                size_1d = Some(n);
                table.reserve(n);
                continue;
            }
            if let Some(rest) = line.strip_prefix("DOMAIN_MIN") {
                let vals: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if vals.len() >= 3 {
                    domain_min = [vals[0], vals[1], vals[2]];
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("DOMAIN_MAX") {
                let vals: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if vals.len() >= 3 {
                    domain_max = [vals[0], vals[1], vals[2]];
                }
                continue;
            }
            // Numeric RGB triplet
            let mut parts = line.split_whitespace();
            if let (Some(sr), Some(sg), Some(sb)) = (parts.next(), parts.next(), parts.next())
                && let (Ok(r), Ok(g), Ok(b)) = (sr.parse::<f32>(), sg.parse::<f32>(), sb.parse::<f32>())
            {
                table.push([r, g, b]);
            }
        }

        if let Some(n) = size_3d {
            let expected = n * n * n;
            if table.len() < expected {
                return Err(format!(
                    "3D LUT expected {expected} entries for size {n}, got {}",
                    table.len()
                ));
            }
            table.truncate(expected);
            Ok(Self {
                title,
                is_3d: true,
                size: n,
                domain_min,
                domain_max,
                table,
            })
        } else if let Some(n) = size_1d {
            if table.len() < n {
                return Err(format!(
                    "1D LUT expected {n} entries, got {}",
                    table.len()
                ));
            }
            table.truncate(n);
            Ok(Self {
                title,
                is_3d: false,
                size: n,
                domain_min,
                domain_max,
                table,
            })
        } else {
            Err("missing LUT_3D_SIZE or LUT_1D_SIZE header".to_string())
        }
    }

    /// Sample this LUT at normalized RGB `(r, g, b)` in `[0.0, 1.0]` using trilinear interpolation.
    #[inline]
    pub fn sample_rgb(&self, r: f32, g: f32, b: f32) -> (f32, f32, f32) {
        let nr = ((r - self.domain_min[0]) / (self.domain_max[0] - self.domain_min[0]).max(1e-5))
            .clamp(0.0, 1.0);
        let ng = ((g - self.domain_min[1]) / (self.domain_max[1] - self.domain_min[1]).max(1e-5))
            .clamp(0.0, 1.0);
        let nb = ((b - self.domain_min[2]) / (self.domain_max[2] - self.domain_min[2]).max(1e-5))
            .clamp(0.0, 1.0);
        let max_i = (self.size - 1) as f32;

        if !self.is_3d {
            let sample_1d = |v: f32, ch: usize| -> f32 {
                let f = v * max_i;
                let i0 = (f.floor() as usize).min(self.size - 1);
                let i1 = (i0 + 1).min(self.size - 1);
                let t = f - i0 as f32;
                self.table[i0][ch] * (1.0 - t) + self.table[i1][ch] * t
            };
            return (
                sample_1d(nr, 0).clamp(0.0, 1.0),
                sample_1d(ng, 1).clamp(0.0, 1.0),
                sample_1d(nb, 2).clamp(0.0, 1.0),
            );
        }

        let fr = nr * max_i;
        let fg = ng * max_i;
        let fb = nb * max_i;
        let r0 = (fr.floor() as usize).min(self.size - 1);
        let g0 = (fg.floor() as usize).min(self.size - 1);
        let b0 = (fb.floor() as usize).min(self.size - 1);
        let r1 = (r0 + 1).min(self.size - 1);
        let g1 = (g0 + 1).min(self.size - 1);
        let b1 = (b0 + 1).min(self.size - 1);
        let tr = fr - r0 as f32;
        let tg = fg - g0 as f32;
        let tb = fb - b0 as f32;

        let n = self.size;
        let at = |ri: usize, gi: usize, bi: usize| self.table[(bi * n + gi) * n + ri];
        let c000 = at(r0, g0, b0);
        let c100 = at(r1, g0, b0);
        let c010 = at(r0, g1, b0);
        let c110 = at(r1, g1, b0);
        let c001 = at(r0, g0, b1);
        let c101 = at(r1, g0, b1);
        let c011 = at(r0, g1, b1);
        let c111 = at(r1, g1, b1);

        let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            let inv = 1.0 - t;
            [
                a[0] * inv + b[0] * t,
                a[1] * inv + b[1] * t,
                a[2] * inv + b[2] * t,
            ]
        };
        let c00 = lerp3(c000, c100, tr);
        let c10 = lerp3(c010, c110, tr);
        let c01 = lerp3(c001, c101, tr);
        let c11 = lerp3(c011, c111, tr);
        let c0 = lerp3(c00, c10, tg);
        let c1 = lerp3(c01, c11, tg);
        let out = lerp3(c0, c1, tb);
        (
            out[0].clamp(0.0, 1.0),
            out[1].clamp(0.0, 1.0),
            out[2].clamp(0.0, 1.0),
        )
    }
}

/// Load & cache a parsed `.cube` LUT file in memory (keyed by path + mtime).
pub fn load_cube_lut_cached(path: &Path) -> Option<std::sync::Arc<CubeLut>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::SystemTime;

    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Option<SystemTime>, Arc<CubeLut>)>>> =
        OnceLock::new();
    let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some((cached_mtime, lut)) = guard.get(path)
        && *cached_mtime == mtime
    {
        return Some(Arc::clone(lut));
    }
    let text = std::fs::read_to_string(path).ok()?;
    let lut = Arc::new(CubeLut::parse_str(&text).ok()?);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 24 {
            guard.clear();
        }
        guard.insert(path.to_path_buf(), (mtime, Arc::clone(&lut)));
    }
    Some(lut)
}

/// Anchor placement for non-destructive per-photo watermark layers (relative to the crop).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WatermarkLayerPos {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
    Center,
    Tiled,
}

impl WatermarkLayerPos {
    pub const ALL: [Self; 6] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
        Self::Center,
        Self::Tiled,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => tr!("Top-L"),
            Self::TopRight => tr!("Top-R"),
            Self::BottomLeft => tr!("Bot-L"),
            Self::BottomRight => tr!("Bot-R"),
            Self::Center => tr!("Center"),
            Self::Tiled => tr!("Tiled"),
        }
    }
}

/// Non-destructive per-photo watermark layer (up to 4 per photo, placed relative to crop,
/// rendered live in Edit preview and baked into exports; stored in `apa:WatermarksJson` XMP).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatermarkLayer {
    pub id: crate::layer_id::LayerId,
    pub name: String,
    pub enabled: bool,
    pub text: String,
    pub image_path: Option<String>,
    pub position: WatermarkLayerPos,
    /// Layer opacity (`0.05..=1.0`).
    pub opacity: f32,
    /// Relative size (`0.05..=0.50`, logo width relative to short edge or text scale multiplier).
    pub scale: f32,
    /// A SwiftUI library watermark (`aaphoto:WatermarkLayers`) instead of this app's text/logo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<crate::swift_watermarks::LibraryWatermark>,
}

impl Default for WatermarkLayer {
    fn default() -> Self {
        Self {
            id: crate::layer_id::LayerId::new(),
            name: "Watermark 1".to_string(),
            enabled: true,
            text: "© PHOTO AGENT".to_string(),
            image_path: None,
            position: WatermarkLayerPos::BottomRight,
            opacity: 0.72,
            scale: 0.18,
            library: None,
        }
    }
}

/// One entry of SwiftUI's develop layer chain (`aaphoto:LayerOrder` tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "camelCase")]
pub enum LayerRef {
    Global,
    Mask(crate::layer_id::LayerId),
    Watermark(crate::layer_id::LayerId),
}

/// Single painted brush dab in normalized post-rotation image coordinates (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BrushDab {
    pub x: f32,
    pub y: f32,
    /// Radius relative to image shorter dimension (`0.005..=0.35`).
    pub radius: f32,
    /// Edge hardness (`0.0` = very soft feather, `1.0` = hard edge).
    pub hardness: f32,
    /// Opacity/flow per dab (`0.05..=1.0`).
    pub flow: f32,
    pub erase: bool,
    /// Stroke (mouse-down … mouse-up) this dab belongs to; dabs of one stroke form one
    /// envelope, strokes build up (SwiftUI `BrushStroke`). 0 = older Rust dab, its own stroke.
    #[serde(default)]
    pub stroke: u32,
    /// Accumulated-opacity ceiling of the stroke (SwiftUI `BrushStroke.density`, ACR `MaskValue`).
    #[serde(default = "default_dab_density")]
    pub density: f32,
}

fn default_dab_density() -> f32 {
    1.0
}

/// Maximum number of local/global/LUT adjustment layers per photo (matches SwiftUI PR #153).
pub const MAX_MASK_LAYERS: usize = 16;

/// Visual rendering style for the Develop mask overlay (`O` to toggle, `Shift+O` to cycle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskOverlayStyle {
    #[default]
    RubyRed,
    Green,
    White,
    AlphaMatte,
}

impl MaskOverlayStyle {
    pub fn cycle(self) -> Self {
        match self {
            Self::RubyRed => Self::Green,
            Self::Green => Self::White,
            Self::White => Self::AlphaMatte,
            Self::AlphaMatte => Self::RubyRed,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::RubyRed => tr!("Ruby Red"),
            Self::Green => tr!("Green"),
            Self::White => tr!("White"),
            Self::AlphaMatte => tr!("B&W Matte"),
        }
    }
}

/// Non-destructive local adjustment & anonymizer layer (stored in `EditSettings::layers`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaskLayer {
    pub id: crate::layer_id::LayerId,
    pub name: String,
    pub kind: MaskKind,
    pub enabled: bool,
    pub inverted: bool,
    pub opacity: f32,
    /// Optional Resolve-style linked source mask ID: shares geometry/alpha with independent
    /// invert, luminance range, opacity, and tonal/anonymizer adjustments.
    pub linked_mask_id: Option<crate::layer_id::LayerId>,

    // Luminance range gating (0.0..=1.0 perceptual luma; 0.0..=1.0 = full range / disabled)
    pub lum_range_min: f32,
    pub lum_range_max: f32,
    pub lum_range_smoothness: f32,
    /// Spatial matte feather (`0.0..=1.0`) applied to the luminance range matte at full resolution
    /// for low/medium blur radii.
    pub lum_range_feather: f32,
    /// SwiftUI's separate low/high luminance feathers (`LuminanceRangeMask.featherLow/High`).
    /// When set, the gate and `lum_range_feather` follow SwiftUI's semantics; otherwise the
    /// symmetric `lum_range_smoothness` gate of older Rust builds applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lum_feather_low: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lum_feather_high: Option<f32>,

    // Brush dabs (for MaskKind::Brush)
    pub dabs: Vec<BrushDab>,

    // Ellipse / Box geometry (for MaskKind::Radial & MaskKind::Box)
    pub cx: f32,
    pub cy: f32,
    pub rx: f32,
    pub ry: f32,
    pub feather: f32,
    /// Normalized rounded corner radius for `MaskKind::Box` (`0.0` = sharp rectangle, `1.0` = full pill/ellipse).
    pub corner_radius: f32,
    /// Shape rotation in degrees, clockwise on screen (SwiftUI `EllipseMaskGeometry.rotation`).
    /// `rx`/`ry` are the true semi-axes along the rotated axes, as fractions of the frame's
    /// width and height.
    #[serde(default)]
    pub rotation: f32,

    // Linear gradient endpoints (for MaskKind::Linear)
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,

    // Local tonal & color adjustments
    pub temperature: f32,
    pub tint: f32,
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub clarity: f32,
    pub dehaze: f32,
    pub sharpness: f32,

    // Local Anonymizer (matches Swift version's Blur + Mosaic + Blackout masked anonymizer)
    pub anonymizer_enabled: bool,
    pub anon_blur: bool,
    pub anon_blur_radius: f32,
    pub anon_mosaic: bool,
    pub anon_mosaic_size: f32,
    #[serde(default)]
    pub anon_blackout: bool,
    #[serde(default)]
    pub anon_mosaic_shape: MosaicShape,
    /// SwiftUI's Redact anonymizer for this mask (`aaphoto:Anonymizer*` in the correction).
    /// Authoritative when set; the `anon_*` fields above are the pre-Redact Rust form, read
    /// through [`MaskLayer::anonymizer_settings`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anonymizer: Option<crate::anonymizer::AnonymizerSettings>,

    // External Adobe `.cube` 3D / 1D LUT file path (used when `kind == MaskKind::Lut`)
    pub lut_path: Option<String>,

    // AI Masking payload & runtime-agnostic prompts (used when `kind == MaskKind::AiMask`;
    // painted `dabs` also apply additively/subtractively on top for AI+Brush refinement!)
    #[serde(default)]
    pub ai_target: Option<crate::ai_masking::AiMaskTarget>,
    #[serde(default)]
    pub ai_points: Vec<crate::ai_masking::AiMaskPoint>,
    #[serde(default)]
    pub ai_box: Option<crate::ai_masking::AiMaskPromptBox>,
    #[serde(default)]
    pub ai_selection_size: crate::ai_masking::AiMaskSelectionSize,
    #[serde(default)]
    pub ai_black_point: f32,
    #[serde(default = "default_ai_white_point")]
    pub ai_white_point: f32,
    #[serde(default)]
    pub ai_blur_radius: f32,
    #[serde(default)]
    pub ai_mask: Option<crate::ai_masking::AiMaskAlpha>,

    /// What a layer read from SwiftUI's `crs:MaskGroupBasedCorrections` carries beyond this
    /// model (the stored AI PNG, embedded LUT, colour-space transform), for a faithful write.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::swift_layers::arc_extra_serde"
    )]
    pub swift: Option<std::sync::Arc<crate::swift_layers::SwiftMaskExtra>>,
}

fn default_ai_white_point() -> f32 {
    1.0
}

impl Default for MaskLayer {
    fn default() -> Self {
        Self {
            id: crate::layer_id::LayerId::new(),
            name: "Brush 1".to_string(),
            kind: MaskKind::Brush,
            enabled: true,
            inverted: false,
            opacity: 1.0,
            linked_mask_id: None,
            lum_range_min: 0.0,
            lum_range_max: 1.0,
            lum_range_smoothness: 0.15,
            lum_range_feather: 0.0,
            lum_feather_low: None,
            lum_feather_high: None,
            dabs: Vec::new(),
            cx: 0.5,
            cy: 0.5,
            rx: 0.22,
            ry: 0.22,
            feather: 0.45,
            corner_radius: 0.0,
            rotation: 0.0,
            x0: 0.5,
            y0: 0.15,
            x1: 0.5,
            y1: 0.75,
            temperature: 0.0,
            tint: 0.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
            sharpness: 0.0,
            anonymizer_enabled: false,
            anon_blur: true,
            anon_blur_radius: 18.0,
            anon_mosaic: true,
            anon_mosaic_size: 28.0,
            anon_blackout: false,
            anon_mosaic_shape: MosaicShape::Square,
            anonymizer: None,
            lut_path: None,
            ai_target: None,
            ai_points: Vec::new(),
            ai_box: None,
            ai_selection_size: crate::ai_masking::AiMaskSelectionSize::Auto,
            ai_black_point: 0.0,
            ai_white_point: 1.0,
            ai_blur_radius: 0.0,
            ai_mask: None,
            swift: None,
        }
    }
}

impl MaskLayer {
    pub fn new(id: crate::layer_id::LayerId, kind: MaskKind, name: String) -> Self {
        let mut layer = Self {
            id,
            name,
            kind,
            ..Default::default()
        };
        if kind == MaskKind::Box {
            layer.feather = 0.08;
        }
        layer
    }

    pub fn has_lum_range(&self) -> bool {
        self.lum_range_min > 0.002 || self.lum_range_max < 0.998
    }

    pub fn reset_adjustments(&mut self) {
        self.temperature = 0.0;
        self.tint = 0.0;
        self.exposure = 0.0;
        self.contrast = 0.0;
        self.highlights = 0.0;
        self.shadows = 0.0;
        self.whites = 0.0;
        self.blacks = 0.0;
        self.saturation = 0.0;
        self.vibrance = 0.0;
        self.clarity = 0.0;
        self.dehaze = 0.0;
        self.sharpness = 0.0;
    }

    /// Resolve geometry source for Resolve-style linked masks (cycle-safe, max 8 hops).
    pub fn resolved_geometry<'a>(&'a self, all_layers: &'a [MaskLayer]) -> &'a MaskLayer {
        let mut cur = self;
        for _ in 0..8 {
            let Some(link_id) = cur.linked_mask_id else {
                break;
            };
            if link_id == cur.id {
                break;
            }
            match all_layers.iter().find(|l| l.id == link_id) {
                Some(next) => cur = next,
                None => break,
            }
        }
        cur
    }

    /// Copy resolved geometry/dabs from linked source onto `self` and clear `linked_mask_id`.
    /// Prevents linked masks (especially Anonymizer layers) from losing geometry when their
    /// source layer is deleted, muted, or dropped during paste/export merges.
    pub fn materialize_from_source(&mut self, all_layers: &[MaskLayer]) {
        if self.linked_mask_id.is_none() {
            return;
        }
        let src = self.resolved_geometry(all_layers).clone();
        self.kind = src.kind;
        self.dabs = src.dabs;
        self.cx = src.cx;
        self.cy = src.cy;
        self.rx = src.rx;
        self.ry = src.ry;
        self.feather = src.feather;
        self.corner_radius = src.corner_radius;
        self.rotation = src.rotation;
        self.x0 = src.x0;
        self.y0 = src.y0;
        self.x1 = src.x1;
        self.y1 = src.y1;
        self.ai_mask = src.ai_mask;
        self.ai_points = src.ai_points;
        self.ai_box = src.ai_box;
        self.ai_selection_size = src.ai_selection_size;
        self.ai_black_point = src.ai_black_point;
        self.ai_white_point = src.ai_white_point;
        self.ai_blur_radius = src.ai_blur_radius;
        self.ai_target = src.ai_target;
        self.linked_mask_id = None;
    }

    pub fn has_tonal_adjustments(&self) -> bool {
        self.temperature.abs() > 1e-3
            || self.tint.abs() > 1e-3
            || self.exposure.abs() > 1e-3
            || self.contrast.abs() > 1e-3
            || self.highlights.abs() > 1e-3
            || self.shadows.abs() > 1e-3
            || self.whites.abs() > 1e-3
            || self.blacks.abs() > 1e-3
            || self.saturation.abs() > 1e-3
            || self.vibrance.abs() > 1e-3
            || self.clarity.abs() > 1e-3
            || self.dehaze.abs() > 1e-3
            || self.sharpness.abs() > 1e-3
    }

    /// True if this layer is enabled and performs any privacy redaction.
    pub fn is_active_anonymizer(&self) -> bool {
        self.enabled && self.anonymizer_settings().is_some_and(|a| a.renders())
    }

    /// The anonymizer this layer applies: the SwiftUI Redact settings, or the pre-Redact Rust
    /// blur/mosaic/blackout switches mapped onto them (Rust sizes were at a 900 px short-side
    /// reference, Redact's at 1080 px; Redact's floors only make an old redaction stronger).
    pub fn anonymizer_settings(&self) -> Option<crate::anonymizer::AnonymizerSettings> {
        if let Some(a) = &self.anonymizer {
            return (!a.is_empty()).then(|| a.clone());
        }
        if !self.anonymizer_enabled {
            return None;
        }
        let p = crate::anonymizer::RedactParameters {
            seed: 0,
            distortion_enabled: false,
            blur_enabled: self.anon_blur,
            mosaic_enabled: self.anon_mosaic,
            blur_radius: self.anon_blur_radius as f64 * 1.2,
            mosaic_size: self.anon_mosaic_size as f64 * 1.2,
            mosaic_shape: self.anon_mosaic_shape,
            cell_noise: 0.0,
            color_noise: 0.0,
            ..Default::default()
        };
        let mut s = crate::anonymizer::AnonymizerSettings::default();
        if self.anon_blur || self.anon_mosaic {
            s.store(&p, Some(0));
        }
        s.black_out = self.anon_blackout.then_some(true);
        (!s.is_empty()).then_some(s)
    }

    /// Replaces this layer's anonymizer (clearing the pre-Redact switches).
    pub fn set_anonymizer(&mut self, settings: Option<crate::anonymizer::AnonymizerSettings>) {
        self.anonymizer = settings.filter(|s| !s.is_empty());
        self.anonymizer_enabled = false;
    }

    /// Edits this layer's anonymizer in place, creating Redact defaults when it has none.
    pub fn edit_anonymizer(&mut self, change: impl FnOnce(&mut crate::anonymizer::AnonymizerSettings)) {
        let mut s = self.anonymizer_settings().unwrap_or_else(|| {
            crate::anonymizer::AnonymizerSettings::redact_defaults(
                crate::anonymizer::AnonymizerSettings::random_seed(),
            )
        });
        change(&mut s);
        self.set_anonymizer(Some(s));
    }

    /// True if this layer has any active tonal/color adjustment, LUT, or anonymizer effect.
    pub fn has_visible_effect(&self) -> bool {
        self.enabled
            && (self.has_tonal_adjustments()
                || (self.kind == MaskKind::Lut && self.lut_path.is_some())
                || self.is_active_anonymizer())
    }

    pub fn to_edit_settings(&self) -> EditSettings {
        EditSettings {
            temperature: self.temperature,
            tint: self.tint,
            exposure: self.exposure,
            contrast: self.contrast,
            highlights: self.highlights,
            shadows: self.shadows,
            whites: self.whites,
            blacks: self.blacks,
            saturation: self.saturation,
            vibrance: self.vibrance,
            clarity: self.clarity,
            dehaze: self.dehaze,
            sharpness: self.sharpness,
            ..Default::default()
        }
    }

    pub fn project_into_crop(&self, crop: CropRect) -> Self {
        let c = crop.sanitized();
        let mut out = self.clone();
        out.cx = (self.cx - c.x) / c.w;
        out.cy = (self.cy - c.y) / c.h;
        out.rx = self.rx / c.w;
        out.ry = self.ry / c.h;
        out.x0 = (self.x0 - c.x) / c.w;
        out.y0 = (self.y0 - c.y) / c.h;
        out.x1 = (self.x1 - c.x) / c.w;
        out.y1 = (self.y1 - c.y) / c.h;
        let scale = 1.0 / c.w.min(c.h).max(0.05);
        for d in &mut out.dabs {
            d.x = (d.x - c.x) / c.w;
            d.y = (d.y - c.y) / c.h;
            d.radius = (d.radius * scale).clamp(0.002, 0.8);
        }
        if let Some(ai) = &self.ai_mask {
            out.ai_mask = Some(ai.crop(c));
        }
        if let Some(b) = self.ai_box {
            out.ai_box = b.project_into_crop(c);
        }
        for pt in &mut out.ai_points {
            pt.x = (pt.x - c.x) / c.w;
            pt.y = (pt.y - c.y) / c.h;
        }
        out
    }

    /// Rasterize this layer's mask into a `w * h` alpha buffer (`0.0..=1.0`, scaled by `opacity`).
    pub fn rasterize_mask(&self, w: usize, h: usize) -> Vec<f32> {
        self.rasterize_geometry_raw(w, h, self.inverted, self.opacity)
    }

    /// Rasterize this layer's mask with Resolve-style `linked_mask_id` geometry resolution and
    /// optional perceptual luminance-range gating + full-resolution spatial feathering.
    pub fn rasterize_mask_with_context(
        &self,
        all_layers: &[MaskLayer],
        w: usize,
        h: usize,
        linear_rgb: Option<&[f32]>,
        bgra: Option<&[u8]>,
    ) -> Vec<f32> {
        let geom = self.resolved_geometry(all_layers);
        let mut mask = geom.rasterize_geometry_raw(w, h, self.inverted, self.opacity);
        if !self.has_lum_range() || w == 0 || h == 0 {
            return mask;
        }
        let lo = self.lum_range_min.clamp(0.0, 1.0);
        let hi = self.lum_range_max.clamp(lo, 1.0);
        let sm = self.lum_range_smoothness.clamp(0.0, 0.5).max(0.004);
        // SwiftUI's asymmetric gate when this range came from (or is written for) SwiftUI.
        let swift = self.lum_feather_low.is_some() || self.lum_feather_high.is_some();
        let fl = self.lum_feather_low.unwrap_or(sm).clamp(0.0, 0.5);
        let fh = self.lum_feather_high.unwrap_or(sm).clamp(0.0, 0.5);
        let gate = move |y: f32| {
            if swift {
                crate::mask_raster::swift_lum_gate(y, lo, hi, fl, fh)
            } else {
                eval_lum_range_gate(y, lo, hi, sm)
            }
        };
        let mut lum_matte = vec![1.0f32; w * h];
        if let Some(lin) = linear_rgb
            && lin.len() >= w * h * 3
        {
            lum_matte.par_iter_mut().enumerate().for_each(|(i, dst)| {
                let o = i * 3;
                let y_lin =
                    (0.2126 * lin[o] + 0.7152 * lin[o + 1] + 0.0722 * lin[o + 2]).clamp(0.0, 1.0);
                // Perceptual gamma (~sRGB) so 0.5 maps cleanly to middle gray
                let y = y_lin.powf(1.0 / 2.2);
                *dst = gate(y);
            });
        } else if let Some(px) = bgra
            && px.len() >= w * h * 4
        {
            lum_matte.par_iter_mut().enumerate().for_each(|(i, dst)| {
                let o = i * 4;
                let r = px[o + 2] as f32 / 255.0;
                let g = px[o + 1] as f32 / 255.0;
                let b = px[o] as f32 / 255.0;
                let y = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
                *dst = gate(y);
            });
        } else {
            return mask;
        }

        if swift {
            crate::mask_raster::swift_spatial_feather(&mut lum_matte, w, h, self.lum_range_feather);
        } else if self.lum_range_feather > 0.005 {
            // Keep full resolution for low/medium feather radii to eliminate pixelation (PR #156)
            let max_sigma = (w.max(h) as f32 * 0.025).clamp(2.0, 24.0);
            let radius = (self.lum_range_feather.clamp(0.0, 1.0) * max_sigma).round() as usize;
            if radius >= 1 {
                box_blur_alpha_separable(&mut lum_matte, w, h, radius);
            }
        }

        mask.par_iter_mut()
            .zip(lum_matte.par_iter())
            .for_each(|(m, l)| {
                *m = (*m * *l).clamp(0.0, 1.0);
            });
        mask
    }

    fn rasterize_geometry_raw(&self, w: usize, h: usize, inverted: bool, opacity: f32) -> Vec<f32> {
        if w == 0 || h == 0 || opacity <= 1e-4 {
            return vec![0.0f32; w * h];
        }
        let key = crate::mask_raster::geometry_key(self, w, h, inverted, opacity);
        let cached = crate::mask_raster::cached(key, || {
            self.rasterize_geometry_uncached(w, h, inverted, opacity)
        });
        (*cached).clone()
    }

    /// Coverage with SwiftUI's semantics (see `mask_raster`).
    fn rasterize_geometry_uncached(&self, w: usize, h: usize, inverted: bool, opacity: f32) -> Vec<f32> {
        let total = w * h;
        let mut mask = match self.kind {
            MaskKind::Radial => crate::mask_raster::shape_mask(
                w,
                h,
                self.cx,
                self.cy,
                self.rx.max(0.001),
                self.ry.max(0.001),
                self.rotation,
                1.0,
                self.feather,
            ),
            MaskKind::Box => crate::mask_raster::shape_mask(
                w,
                h,
                self.cx,
                self.cy,
                self.rx.max(0.001),
                self.ry.max(0.001),
                self.rotation,
                self.corner_radius,
                self.feather,
            ),
            MaskKind::Linear => {
                crate::mask_raster::linear_mask(w, h, self.x0, self.y0, self.x1, self.y1)
            }
            MaskKind::Global | MaskKind::Lut => vec![1.0f32; total],
            MaskKind::Brush | MaskKind::AiMask => {
                let mut m = vec![0.0f32; total];
                if self.kind == MaskKind::AiMask
                    && let Some(ref ai) = self.ai_mask
                {
                    let (inv_w, inv_h) = (1.0 / w as f32, 1.0 / h as f32);
                    m.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
                        let ny = (y as f32 + 0.5) * inv_h;
                        for (x, slot) in row.iter_mut().enumerate() {
                            *slot = ai.sample((x as f32 + 0.5) * inv_w, ny);
                        }
                    });
                    crate::ai_masking::apply_ai_matte_refinement(
                        &mut m,
                        w,
                        h,
                        self.ai_black_point,
                        self.ai_white_point,
                        self.ai_blur_radius,
                    );
                }
                crate::mask_raster::brush_into(&mut m, w, h, &self.dabs);
                m
            }
        };
        let op = opacity.clamp(0.0, 1.0);
        if inverted || (op - 1.0).abs() > 1e-3 {
            mask.par_iter_mut().for_each(|v| {
                let m = if inverted { 1.0 - *v } else { *v };
                *v = (m * op).clamp(0.0, 1.0);
            });
        }
        mask
    }
}

#[inline(always)]
fn eval_lum_range_gate(y: f32, lo: f32, hi: f32, sm: f32) -> f32 {
    let low_edge = if lo <= 0.002 {
        1.0
    } else {
        let t = ((y - (lo - sm)) / (2.0 * sm)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let high_edge = if hi >= 0.998 {
        1.0
    } else {
        let t = (((hi + sm) - y) / (2.0 * sm)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    low_edge.min(high_edge)
}

/// Fast separable 2-pass box blur on a single-channel `f32` alpha matte (full resolution for smooth feathering).
fn box_blur_alpha_separable(buf: &mut [f32], w: usize, h: usize, radius: usize) {
    if w < 2 || h < 2 || radius == 0 || buf.len() < w * h {
        return;
    }
    let r = radius.min(w.max(h));
    let mut tmp = vec![0.0f32; w * h];
    box_blur_horizontal_f32(buf, &mut tmp, w, h, r);
    box_blur_vertical_f32(&tmp, buf, w, h, r);
    for v in buf.iter_mut() {
        *v = v.clamp(0.0, 1.0);
    }
}

/// Per-color HSL / Color Density adjustment band (`-100.0..=100.0`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HslAdjustment {
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
}

impl HslAdjustment {
    pub fn is_zero(&self) -> bool {
        self.hue.abs() < 1e-3 && self.saturation.abs() < 1e-3 && self.luminance.abs() < 1e-3
    }
}

/// 8 vectorscope-aligned HSL channels matching Lightroom / ACR / SwiftUI Aagedal Photo Agent.
pub const HSL_CHANNEL_NAMES: [&str; 8] = [
    "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta",
];
/// [`HSL_CHANNEL_NAMES`] for the UI, translated. The names themselves stay English: they
/// are Camera Raw's XMP keys.
pub fn hsl_channel_label(index: usize) -> &'static str {
    match index {
        0 => tr!("Red"),
        1 => tr!("Orange"),
        2 => tr!("Yellow"),
        3 => tr!("Green"),
        4 => tr!("Aqua"),
        5 => tr!("Blue"),
        6 => tr!("Purple"),
        7 => tr!("Magenta"),
        _ => "",
    }
}

#[allow(dead_code)]
pub const HSL_CHANNEL_CENTERS_DEG: [f32; 8] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 280.0, 320.0];
pub const HSL_CHANNEL_HEX: [u32; 8] = [
    0xe5484d, 0xf76b15, 0xeab308, 0x30a46c, 0x2ec4b6, 0x3b82f6, 0x9b5de5, 0xec4899,
];

/// White balance presets (`(temperature, tint)` offsets in `-100..=100`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhiteBalancePreset {
    AsShot,
    Daylight,
    Cloudy,
    Shade,
    Tungsten,
    Fluorescent,
}

impl WhiteBalancePreset {
    pub const ALL: [Self; 6] = [
        Self::AsShot,
        Self::Daylight,
        Self::Cloudy,
        Self::Shade,
        Self::Tungsten,
        Self::Fluorescent,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::AsShot => tr!("As Shot"),
            Self::Daylight => tr!("Daylight"),
            Self::Cloudy => tr!("Cloudy"),
            Self::Shade => tr!("Shade"),
            Self::Tungsten => tr!("Tungsten"),
            Self::Fluorescent => tr!("Fluorescent"),
        }
    }

    pub fn temp_tint(self) -> (f32, f32) {
        match self {
            Self::AsShot => (0.0, 0.0),
            Self::Daylight => (4.0, 2.0),
            Self::Cloudy => (16.0, 5.0),
            Self::Shade => (28.0, 8.0),
            Self::Tungsten => (-34.0, -4.0),
            Self::Fluorescent => (-12.0, 18.0),
        }
    }
}

/// Active channel for the interactive Tone Curve widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CurveChannel {
    #[default]
    Rgb,
    Red,
    Green,
    Blue,
}

impl CurveChannel {
    pub const ALL: [Self; 4] = [Self::Rgb, Self::Red, Self::Green, Self::Blue];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Red => tr!("Red"),
            Self::Green => tr!("Green"),
            Self::Blue => tr!("Blue"),
        }
    }

    pub fn hex(self) -> u32 {
        match self {
            Self::Rgb => 0xe5e7eb,
            Self::Red => 0xef4444,
            Self::Green => 0x22c55e,
            Self::Blue => 0x3b82f6,
        }
    }
}

/// Saved named Develop version / snapshot stored non-destructively inside XMP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditVersion {
    pub id: u64,
    pub name: String,
    pub settings_json: String,
}

/// Selective copy/paste filter for batch-syncing Develop settings across photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectiveEditMask {
    pub tone: bool,
    pub color: bool,
    pub hsl: bool,
    pub curves: bool,
    pub detail: bool,
    pub film: bool,
    pub geometry: bool,
    pub layers: bool,
}

impl Default for SelectiveEditMask {
    fn default() -> Self {
        Self {
            tone: true,
            color: true,
            hsl: true,
            curves: true,
            detail: true,
            film: true,
            geometry: false,
            layers: false,
        }
    }
}

/// Per-image or default RAW decode profile (matching SwiftUI `RAWDecodeProfile`).
/// Persisted in XMP as `aaphoto:RAWDecodeProfile` / `apa:RawDecodeProfile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RawDecodeProfile {
    /// Camera-matched RAW decode with gentle tone/color boost (closer to Finder/Preview). Default.
    #[default]
    Camera,
    /// Neutral linear RAW decode without camera tone boost.
    Linear,
}

impl RawDecodeProfile {
    pub const ALL: [Self; 2] = [Self::Camera, Self::Linear];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Linear => "linear",
        }
    }

    pub fn from_stored_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "linear" | "flat" => Some(Self::Linear),
            "camera" | "native" => Some(Self::Camera),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => tr!("Camera RAW"),
            Self::Linear => tr!("Linear RAW"),
        }
    }

    /// Applies a smooth camera-matched tone & color response curve in scene-linear light
    /// for `RawDecodeProfile::Camera` (subtle shadow depth, midtone micro-contrast, and
    /// gentle color richness while preserving HDR highlight headroom).
    pub fn apply_camera_profile_to_linear(lin: &mut LinearImage) {
        lin.pixels.par_chunks_exact_mut(3).for_each(|px| {
            let r = px[0].max(0.0);
            let g = px[1].max(0.0);
            let b = px[2].max(0.0);
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            if luma <= 1e-6 {
                return;
            }
            // Camera-like gentle midtone boost + smooth highlight preservation
            let sdr_l = luma.min(1.0);
            let curve = sdr_l.powf(0.93) * (1.0 + 0.08 * (1.0 - sdr_l));
            let target_l = if luma > 1.0 {
                curve + (luma - 1.0)
            } else {
                curve
            };
            let gain = (target_l / luma).clamp(0.5, 2.0);
            let mut nr = r * gain;
            let mut ng = g * gain;
            let mut nb = b * gain;
            // Subtle camera-matched chroma richness (+6%)
            let nl = 0.2126 * nr + 0.7152 * ng + 0.0722 * nb;
            nr = (nl + (nr - nl) * 1.06).max(0.0);
            ng = (nl + (ng - nl) * 1.06).max(0.0);
            nb = (nl + (nb - nl) * 1.06).max(0.0);
            px[0] = nr;
            px[1] = ng;
            px[2] = nb;
        });
    }
}

/// Display tone-mapping curve used when rendering SDR linear light into `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ToneMappingMode {
    /// Clean shoulder soft-clip (exact identity when no tonal edits are active).
    #[default]
    Standard,
    /// Filmic AgX display transform with smooth chromatic highlight desaturation.
    AgX,
}

impl ToneMappingMode {
    pub fn code(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::AgX => "agx",
        }
    }

    pub fn from_code(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "agx" | "filmic" => Self::AgX,
            _ => Self::Standard,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => tr!("Standard"),
            Self::AgX => "AgX",
        }
    }
}

/// Non-destructive editing parameters for a photo (no gen-AI).
/// Persisted in the photo's XMP (`apa:` + Adobe Camera Raw `crs:` namespaces).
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
    /// Color-preserving highlight reconstruction (`0.0..=100.0`).
    pub highlight_recovery: f32,
    /// SDR display tone-mapping operator (`Standard` or `AgX`).
    pub tone_mapping: ToneMappingMode,
    /// Optional per-image RAW decode profile override (`None` = inherit app default).
    /// Persisted in XMP as `aaphoto:RAWDecodeProfile` / `apa:RawDecodeProfile`.
    pub raw_decode_profile: Option<RawDecodeProfile>,

    // Color
    pub temperature: f32,
    pub tint: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub density: f32,
    pub black_and_white: bool,

    // 8-channel HSL / Color Mixer (Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta)
    pub hsl: [HslAdjustment; 8],

    // Color Grading / Split Toning
    pub split_shadow_hue: f32,
    pub split_shadow_sat: f32,
    pub split_highlight_hue: f32,
    pub split_highlight_sat: f32,
    pub split_balance: f32,

    // Detail & Classic Noise Reduction
    pub sharpness: f32,
    pub clarity: f32,
    pub dehaze: f32,
    /// Edge-preserving luminance noise reduction (`0.0..=100.0`).
    pub luma_noise_reduction: f32,
    /// YCbCr chroma-only color noise reduction (`0.0..=100.0`).
    pub chroma_noise_reduction: f32,

    // Film Emulation & Optical Effects
    pub vignette_amount: f32,
    pub vignette_midpoint: f32,
    pub vignette_feather: f32,
    pub grain_amount: f32,
    pub grain_size: f32,
    pub halation: f32,
    pub bloom: f32,
    /// Optical lens-edge softness blur (`0.0..=100.0`, center remains tack sharp).
    pub edge_blur: f32,

    // 5-point RGB + per-channel tone curves (y values at x = 0.0, 0.25, 0.5, 0.75, 1.0)
    pub tone_curve: [f32; 5],
    pub tone_curve_r: [f32; 5],
    pub tone_curve_g: [f32; 5],
    pub tone_curve_b: [f32; 5],
    /// Full point lists of curves read from XMP (see `tone_points`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone_curve_points: Option<crate::tone_points::ToneCurvePoints>,

    // Geometry: 90-degree CW rotations (0..=3), fine straighten (-45..=45°), flips, crop
    pub rotation_quarter_turns: u8,
    pub straighten_degrees: f32,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub crop: CropRect,

    // Non-destructive privacy redaction / anonymization regions (legacy support)
    pub redactions: Vec<RedactRegion>,

    /// SwiftUI's global (whole-frame) Redact anonymizer, `aaphoto:Anonymizer*` at the top level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anonymizer: Option<crate::anonymizer::AnonymizerSettings>,

    // Non-destructive local adjustment, extra global, LUT & masked anonymizer layers
    pub layers: Vec<MaskLayer>,

    // Non-destructive per-photo watermark layers (up to 4, placed relative to crop)
    pub watermarks: Vec<WatermarkLayer>,

    /// SwiftUI's develop layer chain (`aaphoto:LayerOrder` / `GlobalLayerIndex`): where the
    /// global adjustments and library watermarks sit among the masks. Empty = the canonical
    /// order (global, then masks in `layers` order, then watermarks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_order: Vec<LayerRef>,

    // Named Develop snapshots / versions (non-recursive JSON payloads)
    pub versions: Vec<EditVersion>,
    /// Optional named version designated as the default for Export/Deliver outside Develop (PR #156).
    pub default_version_id: Option<u64>,

    // High Dynamic Range (HDR) editing: unbounded linear light above 1.0 (SDR diffuse white = 203 nits)
    pub hdr_enabled: bool,
    /// Target HDR highlight headroom above SDR white in stops (0.5..=4.0, default 2.0 stops ≈ 812 nits)
    pub hdr_headroom_stops: f32,

    /// Which XMP packet these settings were read from, and their values then: the base of the
    /// develop three-way merge on save. Never serialized and ignored by equality.
    #[serde(skip)]
    pub xmp_provenance: crate::metadata::develop_xmp::XmpProvenance,
}

/// Individual Develop adjustment sections that can be temporarily muted (Eye toggle, matching SwiftUI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DevelopSection {
    Color,
    Exposure,
    Detail,
    ToneCurve,
    Hsl,
    Film,
    Anonymizer,
}

impl DevelopSection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Color => tr!("Color"),
            Self::Exposure => tr!("Exposure"),
            Self::Detail => tr!("Detail & NR"),
            Self::ToneCurve => tr!("Tone Curve"),
            Self::Hsl => tr!("HSL / Color Mixer"),
            Self::Film => tr!("Film & Optical"),
            Self::Anonymizer => tr!("Anonymizer"),
        }
    }
}

impl EditSettings {
    /// Returns a render-only copy with all sections in `muted` bypassed (non-destructive).
    pub fn with_muted_sections(
        &self,
        muted: &std::collections::HashSet<DevelopSection>,
    ) -> Self {
        if muted.is_empty() {
            return self.clone();
        }
        let mut s = self.clone();
        if muted.contains(&DevelopSection::Color) {
            s.temperature = 0.0;
            s.tint = 0.0;
            s.saturation = 0.0;
            s.vibrance = 0.0;
            s.density = 0.0;
            s.black_and_white = false;
        }
        if muted.contains(&DevelopSection::Exposure) {
            s.exposure = 0.0;
            s.contrast = 0.0;
            s.highlights = 0.0;
            s.shadows = 0.0;
            s.whites = 0.0;
            s.blacks = 0.0;
            s.highlight_recovery = 0.0;
            s.tone_mapping = ToneMappingMode::Standard;
        }
        if muted.contains(&DevelopSection::Detail) {
            s.sharpness = 0.0;
            s.clarity = 0.0;
            s.dehaze = 0.0;
            s.luma_noise_reduction = 0.0;
            s.chroma_noise_reduction = 0.0;
        }
        if muted.contains(&DevelopSection::ToneCurve) {
            s.tone_curve = DEFAULT_TONE_CURVE;
            s.tone_curve_r = DEFAULT_TONE_CURVE;
            s.tone_curve_g = DEFAULT_TONE_CURVE;
            s.tone_curve_b = DEFAULT_TONE_CURVE;
            s.tone_curve_points = None;
        }
        if muted.contains(&DevelopSection::Hsl) {
            s.hsl = [HslAdjustment::default(); 8];
            s.split_shadow_sat = 0.0;
            s.split_highlight_sat = 0.0;
        }
        if muted.contains(&DevelopSection::Film) {
            s.vignette_amount = 0.0;
            s.grain_amount = 0.0;
            s.halation = 0.0;
            s.bloom = 0.0;
            s.edge_blur = 0.0;
        }
        if muted.contains(&DevelopSection::Anonymizer) {
            s.redactions.clear();
            s.anonymizer = None;
            for layer in &mut s.layers {
                layer.anonymizer_enabled = false;
                layer.anonymizer = None;
            }
        }
        s
    }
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
            highlight_recovery: 0.0,
            tone_mapping: ToneMappingMode::Standard,
            raw_decode_profile: None,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            density: 0.0,
            black_and_white: false,
            hsl: [HslAdjustment::default(); 8],
            split_shadow_hue: 220.0,
            split_shadow_sat: 0.0,
            split_highlight_hue: 40.0,
            split_highlight_sat: 0.0,
            split_balance: 0.0,
            sharpness: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
            luma_noise_reduction: 0.0,
            chroma_noise_reduction: 0.0,
            vignette_amount: 0.0,
            vignette_midpoint: 50.0,
            vignette_feather: 50.0,
            grain_amount: 0.0,
            grain_size: 25.0,
            halation: 0.0,
            bloom: 0.0,
            edge_blur: 0.0,
            tone_curve: DEFAULT_TONE_CURVE,
            tone_curve_r: DEFAULT_TONE_CURVE,
            tone_curve_g: DEFAULT_TONE_CURVE,
            tone_curve_b: DEFAULT_TONE_CURVE,
            tone_curve_points: None,
            rotation_quarter_turns: 0,
            straighten_degrees: 0.0,
            flip_horizontal: false,
            flip_vertical: false,
            crop: CropRect::default(),
            redactions: Vec::new(),
            anonymizer: None,
            layers: Vec::new(),
            watermarks: Vec::new(),
            layer_order: Vec::new(),
            versions: Vec::new(),
            default_version_id: None,
            hdr_enabled: false,
            hdr_headroom_stops: 2.0,
            xmp_provenance: Default::default(),
        }
    }
}

impl EditSettings {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    pub fn has_hsl(&self) -> bool {
        self.hsl.iter().any(|h| !h.is_zero())
    }

    pub fn has_split_toning(&self) -> bool {
        self.split_shadow_sat.abs() > 0.1 || self.split_highlight_sat.abs() > 0.1
    }

    pub fn has_tonal_or_color_edits(&self) -> bool {
        self.exposure.abs() > 1e-4
            || self.contrast.abs() > 1e-4
            || self.highlights.abs() > 1e-4
            || self.shadows.abs() > 1e-4
            || self.whites.abs() > 1e-4
            || self.blacks.abs() > 1e-4
            || self.highlight_recovery.abs() > 1e-4
            || self.tone_mapping != ToneMappingMode::Standard
            || self.temperature.abs() > 1e-4
            || self.tint.abs() > 1e-4
            || self.saturation.abs() > 1e-4
            || self.vibrance.abs() > 1e-4
            || self.density.abs() > 1e-4
            || self.dehaze.abs() > 1e-4
            || self.black_and_white
            || self.hdr_enabled
            || self.has_hsl()
            || self.has_split_toning()
    }

    /// Maximum linear scene luminance allowed in HDR mode (`1.0` = SDR diffuse white 203 nits).
    pub fn hdr_peak_linear(&self) -> f32 {
        if self.hdr_enabled {
            2.0f32.powf(self.hdr_headroom_stops.clamp(0.5, 4.0))
        } else {
            1.0
        }
    }

    #[allow(dead_code)]
    pub fn has_tone_curve(&self) -> bool {
        [CurveChannel::Rgb, CurveChannel::Red, CurveChannel::Green, CurveChannel::Blue]
            .into_iter()
            .any(|ch| crate::tone_points::effective(self, ch).is_modified())
    }

    pub fn curve_is_modified(curve: &[f32; 5]) -> bool {
        curve
            .iter()
            .zip(DEFAULT_TONE_CURVE.iter())
            .any(|(a, b)| (a - b).abs() > 1e-3)
    }

    pub fn curve_for_channel(&self, ch: CurveChannel) -> &[f32; 5] {
        match ch {
            CurveChannel::Rgb => &self.tone_curve,
            CurveChannel::Red => &self.tone_curve_r,
            CurveChannel::Green => &self.tone_curve_g,
            CurveChannel::Blue => &self.tone_curve_b,
        }
    }

    pub fn curve_for_channel_mut(&mut self, ch: CurveChannel) -> &mut [f32; 5] {
        match ch {
            CurveChannel::Rgb => &mut self.tone_curve,
            CurveChannel::Red => &mut self.tone_curve_r,
            CurveChannel::Green => &mut self.tone_curve_g,
            CurveChannel::Blue => &mut self.tone_curve_b,
        }
    }

    /// Snapshot current settings (excluding `versions` to avoid recursion) as a named version.
    pub fn save_named_version(&mut self, name: String) -> u64 {
        let next_id = self.versions.iter().map(|v| v.id).max().unwrap_or(0) + 1;
        let mut snap = self.clone();
        snap.versions.clear();
        snap.default_version_id = None;
        let settings_json = serde_json::to_string(&snap).unwrap_or_default();
        self.versions.push(EditVersion {
            id: next_id,
            name,
            settings_json,
        });
        next_id
    }

    /// Load a named version into `self`, preserving the full `versions` list and `default_version_id`.
    pub fn apply_named_version(&mut self, version_id: u64) -> bool {
        let Some(json) = self
            .versions
            .iter()
            .find(|v| v.id == version_id)
            .map(|v| v.settings_json.clone())
        else {
            return false;
        };
        if let Ok(mut loaded) = serde_json::from_str::<EditSettings>(&json) {
            loaded.versions = std::mem::take(&mut self.versions);
            loaded.default_version_id = self.default_version_id;
            *self = loaded;
            return true;
        }
        false
    }

    /// Promote a named version to Main Edit and clear `default_version_id` (PR #156).
    pub fn promote_version_to_main(&mut self, version_id: u64) -> bool {
        if !self.apply_named_version(version_id) {
            return false;
        }
        self.default_version_id = None;
        true
    }

    /// Resolve effective settings for Export/Deliver outside Develop: honors `default_version_id`
    /// while union-preserving any Anonymizer redactions & masked anonymizer layers saved on Main (PR #156).
    pub fn resolve_export_settings(&self) -> EditSettings {
        let Some(def_id) = self.default_version_id else {
            return self.clone();
        };
        let Some(ver) = self.versions.iter().find(|v| v.id == def_id) else {
            return self.clone();
        };
        let Ok(mut resolved) = serde_json::from_str::<EditSettings>(&ver.settings_json) else {
            return self.clone();
        };
        for r in &self.redactions {
            if !resolved.redactions.contains(r) {
                resolved.redactions.push(*r);
            }
        }
        resolved.anonymizer = crate::anonymizer::AnonymizerSettings::at_least_as_strong(
            resolved.anonymizer.as_ref(),
            self.anonymizer.as_ref(),
        );
        let mut next_layer_id = crate::layer_id::LayerId::new();
        for main_layer in &self.layers {
            if main_layer.is_active_anonymizer()
                && !resolved
                    .layers
                    .iter()
                    .any(|l| l.is_active_anonymizer() && l.name == main_layer.name)
            {
                let mut mat = main_layer.clone();
                mat.materialize_from_source(&self.layers);
                mat.id = next_layer_id;
                next_layer_id = crate::layer_id::LayerId::new();
                resolved.layers.push(mat);
            }
        }
        resolved
    }

    /// Remove a layer by ID, first materializing geometry onto any linked layers that pointed to it (PR #153).
    pub fn remove_layer_preserving_links(&mut self, layer_id: crate::layer_id::LayerId) -> bool {
        let snapshot = self.layers.clone();
        for layer in &mut self.layers {
            if layer.linked_mask_id == Some(layer_id) {
                layer.materialize_from_source(&snapshot);
            }
        }
        let before = self.layers.len();
        self.layers.retain(|l| l.id != layer_id);
        self.layers.len() != before
    }

    /// Transient `D`-hold preview (PR #147 & #154): mute global & local tonal/color/film/detail
    /// adjustments while preserving crop, rotation, straighten, flips, watermarks, and all
    /// Anonymizer redactions (materializing any linked anonymizer masks first).
    pub fn with_edits_muted_keeping_crop_and_redactions(&self) -> EditSettings {
        let mut out = EditSettings {
            rotation_quarter_turns: self.rotation_quarter_turns,
            straighten_degrees: self.straighten_degrees,
            flip_horizontal: self.flip_horizontal,
            flip_vertical: self.flip_vertical,
            crop: self.crop,
            redactions: self.redactions.clone(),
            watermarks: self.watermarks.clone(),
            hdr_enabled: self.hdr_enabled,
            hdr_headroom_stops: self.hdr_headroom_stops,
            ..Default::default()
        };
        for layer in &self.layers {
            if layer.is_active_anonymizer() {
                let mut anon = layer.clone();
                anon.materialize_from_source(&self.layers);
                anon.reset_adjustments();
                out.layers.push(anon);
            }
        }
        out
    }

    /// Transient `M`-hold "Before" preview (PR #147 & #151): full unedited, uncropped original
    /// (keeps rotation & active Anonymizer redactions so redacted regions never leak unredacted).
    pub fn with_only_redactions_uncropped(&self) -> EditSettings {
        let mut out = EditSettings {
            rotation_quarter_turns: self.rotation_quarter_turns,
            redactions: self.redactions.clone(),
            ..Default::default()
        };
        for layer in &self.layers {
            if layer.is_active_anonymizer() {
                let mut anon = layer.clone();
                anon.materialize_from_source(&self.layers);
                anon.reset_adjustments();
                out.layers.push(anon);
            }
        }
        out
    }

    /// True if this photo has any active privacy redaction (legacy boxes or masked Anonymizer layer).
    pub fn has_active_redactions(&self) -> bool {
        !self.redactions.is_empty()
            || self.anonymizer.as_ref().is_some_and(|a| a.renders())
            || self.layers.iter().any(MaskLayer::is_active_anonymizer)
    }

    /// Selectively merge fields from `source` into `self` according to `mask`.
    pub fn apply_selective(&mut self, source: &EditSettings, mask: SelectiveEditMask) {
        if mask.tone {
            self.exposure = source.exposure;
            self.contrast = source.contrast;
            self.highlights = source.highlights;
            self.shadows = source.shadows;
            self.whites = source.whites;
            self.blacks = source.blacks;
            self.highlight_recovery = source.highlight_recovery;
            self.tone_mapping = source.tone_mapping;
            self.hdr_enabled = source.hdr_enabled;
            self.hdr_headroom_stops = source.hdr_headroom_stops;
        }
        if mask.color {
            self.temperature = source.temperature;
            self.tint = source.tint;
            self.saturation = source.saturation;
            self.vibrance = source.vibrance;
            self.density = source.density;
            self.black_and_white = source.black_and_white;
            self.split_shadow_hue = source.split_shadow_hue;
            self.split_shadow_sat = source.split_shadow_sat;
            self.split_highlight_hue = source.split_highlight_hue;
            self.split_highlight_sat = source.split_highlight_sat;
            self.split_balance = source.split_balance;
        }
        if mask.hsl {
            self.hsl = source.hsl;
        }
        if mask.curves {
            self.tone_curve = source.tone_curve;
            self.tone_curve_r = source.tone_curve_r;
            self.tone_curve_g = source.tone_curve_g;
            self.tone_curve_b = source.tone_curve_b;
            self.tone_curve_points = source.tone_curve_points.clone();
        }
        if mask.detail {
            self.sharpness = source.sharpness;
            self.clarity = source.clarity;
            self.dehaze = source.dehaze;
            self.luma_noise_reduction = source.luma_noise_reduction;
            self.chroma_noise_reduction = source.chroma_noise_reduction;
        }
        if mask.film {
            self.vignette_amount = source.vignette_amount;
            self.vignette_midpoint = source.vignette_midpoint;
            self.vignette_feather = source.vignette_feather;
            self.grain_amount = source.grain_amount;
            self.grain_size = source.grain_size;
            self.halation = source.halation;
            self.bloom = source.bloom;
            self.edge_blur = source.edge_blur;
        }
        if mask.geometry {
            self.rotation_quarter_turns = source.rotation_quarter_turns;
            self.straighten_degrees = source.straighten_degrees;
            self.flip_horizontal = source.flip_horizontal;
            self.flip_vertical = source.flip_vertical;
            self.crop = source.crop;
        }
        if mask.layers {
            // Preserve existing active Anonymizer layers on the target photo (materializing any
            // linked geometry first so dropping their source mask never weakens privacy!).
            let preserved_anon: Vec<MaskLayer> = self
                .layers
                .iter()
                .filter(|l| l.is_active_anonymizer())
                .map(|l| {
                    let mut m = l.clone();
                    m.materialize_from_source(&self.layers);
                    m
                })
                .collect();
            self.layers = source.layers.clone();
            // Privacy rule: a paste may turn the global anonymizer on or strengthen it, never
            // turn it off or weaken it.
            self.anonymizer = crate::anonymizer::AnonymizerSettings::at_least_as_strong(
                self.anonymizer.as_ref(),
                source.anonymizer.as_ref(),
            );
            let mut next_id = crate::layer_id::LayerId::new();
            for mut anon in preserved_anon {
                let dup = self.layers.iter().any(|dst| {
                    dst.is_active_anonymizer()
                        && dst.kind == anon.kind
                        && (dst.cx - anon.cx).abs() < 1e-3
                        && (dst.cy - anon.cy).abs() < 1e-3
                        && (dst.rx - anon.rx).abs() < 1e-3
                        && (dst.ry - anon.ry).abs() < 1e-3
                        && dst.dabs.len() == anon.dabs.len()
                        && dst.ai_mask.is_some() == anon.ai_mask.is_some()
                });
                if !dup {
                    if self.layers.iter().any(|l| l.id == anon.id) {
                        anon.id = next_id;
                        next_id = crate::layer_id::LayerId::new();
                    }
                    self.layers.push(anon);
                }
            }
            self.watermarks = source.watermarks.clone();
            // Never weaken or erase existing privacy redactions on the target photo during paste;
            // merge any non-duplicate source redactions on top of existing ones.
            for src_r in &source.redactions {
                let already = self.redactions.iter().any(|dst_r| {
                    (dst_r.x - src_r.x).abs() < 1e-3
                        && (dst_r.y - src_r.y).abs() < 1e-3
                        && (dst_r.w - src_r.w).abs() < 1e-3
                        && (dst_r.h - src_r.h).abs() < 1e-3
                        && dst_r.style == src_r.style
                });
                if !already {
                    self.redactions.push(*src_r);
                }
            }
        }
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

/// Compute `(temperature, tint)` in `-100..=100` that neutralizes a sampled linear RGB pixel
/// (White Balance eyedropper).
pub fn compute_wb_from_neutral_rgb(r: f32, g: f32, b: f32) -> (f32, f32) {
    let r = r.max(1e-4);
    let g = g.max(1e-4);
    let b = b.max(1e-4);
    let avg = (r + g + b) / 3.0;
    // Required multipliers to neutralize: mr = avg/r, mg = avg/g, mb = avg/b
    // In PrecomputedParams: wb_r ~ 1 + 0.35*t + 0.15*ti, wb_g ~ 1 - 0.25*ti, wb_b ~ 1 - 0.35*t + 0.15*ti
    let mr = avg / r;
    let mg = avg / g;
    let mb = avg / b;
    let temp = (((mr - mb) / (mr + mb).max(1e-4)) / 0.35 * 100.0).clamp(-100.0, 100.0);
    let rb_mean = 0.5 * (mr + mb);
    let tint = (((rb_mean - mg) / (rb_mean + mg).max(1e-4)) / 0.40 * 100.0).clamp(-100.0, 100.0);
    (temp.round(), tint.round())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeMode {
    Waveform,
    Parade,
    Vectorscope,
    Chromaticity,
    Histogram,
}

impl ScopeMode {
    /// The 4 multi-scope cards displayed in the Develop sidebar (matching SwiftUI 3.0.0-beta.10).
    pub const DEVELOP_DEFAULT_ORDER: [Self; 4] = [
        Self::Waveform,
        Self::Vectorscope,
        Self::Parade,
        Self::Chromaticity,
    ];

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Waveform => "waveform",
            Self::Parade => "parade",
            Self::Vectorscope => "vectorscope",
            Self::Chromaticity => "chromaticity",
            Self::Histogram => "histogram",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        match s.trim() {
            "waveform" => Some(Self::Waveform),
            "parade" => Some(Self::Parade),
            "vectorscope" => Some(Self::Vectorscope),
            "chromaticity" => Some(Self::Chromaticity),
            "histogram" => Some(Self::Histogram),
            _ => None,
        }
    }

    pub fn full_label(self) -> &'static str {
        match self {
            Self::Waveform => tr!("Waveform"),
            Self::Parade => tr!("RGB Parade"),
            Self::Vectorscope => tr!("Vectorscope"),
            Self::Chromaticity => tr!("Chromaticity"),
            Self::Histogram => tr!("Histogram"),
        }
    }

    pub fn decode_develop_expanded(raw: &str) -> Vec<Self> {
        Self::decode_expanded_with_default(raw, &[Self::Waveform, Self::Vectorscope])
    }

    pub fn decode_analysis_expanded(raw: &str) -> Vec<Self> {
        Self::decode_expanded_with_default(raw, &Self::DEVELOP_DEFAULT_ORDER)
    }

    pub fn decode_expanded_with_default(raw: &str, default_expanded: &[Self]) -> Vec<Self> {
        let trimmed = raw.trim();
        if trimmed == "none" {
            return Vec::new();
        }
        let mut parsed = Vec::new();
        for tok in trimmed.split(',') {
            if let Some(m) = Self::from_key(tok)
                && Self::DEVELOP_DEFAULT_ORDER.contains(&m)
                && !parsed.contains(&m)
            {
                parsed.push(m);
            }
        }
        if parsed.is_empty() {
            default_expanded.to_vec()
        } else {
            parsed
        }
    }

    #[allow(dead_code)]
    pub fn reordered(order: &[Self], moving: Self, to: Self) -> Vec<Self> {
        if moving == to {
            return order.to_vec();
        }
        let Some(src) = order.iter().position(|&m| m == moving) else {
            return order.to_vec();
        };
        let Some(dst) = order.iter().position(|&m| m == to) else {
            return order.to_vec();
        };
        let mut next = order.to_vec();
        let item = next.remove(src);
        next.insert(dst, item);
        next
    }

    /// `ScopeViewModel.ScopeMode.allCases`: SwiftUI writes the expanded scopes in this order
    /// (`DevelopMultiScopeView.encodeModes`), which differs from the default card order.
    const SWIFT_CASE_ORDER: [Self; 4] = [Self::Waveform, Self::Parade, Self::Vectorscope, Self::Chromaticity];

    pub fn encode_develop_expanded(modes: &[Self]) -> String {
        if modes.is_empty() {
            return "none".to_string();
        }
        Self::SWIFT_CASE_ORDER
            .iter()
            .filter(|m| modes.contains(m))
            .map(|m| m.as_key())
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn decode_develop_order(raw: &str) -> Vec<Self> {
        let mut result = Vec::new();
        for tok in raw.split(',') {
            if let Some(m) = Self::from_key(tok)
                && Self::DEVELOP_DEFAULT_ORDER.contains(&m)
                && !result.contains(&m)
            {
                result.push(m);
            }
        }
        for fallback in Self::DEVELOP_DEFAULT_ORDER {
            if !result.contains(&fallback) {
                result.push(fallback);
            }
        }
        result
    }

    pub fn encode_develop_order(order: &[Self]) -> String {
        order
            .iter()
            .map(|m| m.as_key())
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// Target color gamut for interactive Gamut Clipping Soft-Proof overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GamutProofTarget {
    #[default]
    Off,
    Srgb,
    DisplayP3,
    AdobeRgb,
    Rec2020,
}

impl GamutProofTarget {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Srgb,
            Self::Srgb => Self::DisplayP3,
            Self::DisplayP3 => Self::AdobeRgb,
            Self::AdobeRgb => Self::Rec2020,
            Self::Rec2020 => Self::Off,
        }
    }

    #[allow(dead_code)]
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => tr!("Gamut"),
            Self::Srgb => tr!("Proof: sRGB"),
            Self::DisplayP3 => tr!("Proof: P3"),
            Self::AdobeRgb => tr!("Proof: AdobeRGB"),
            Self::Rec2020 => tr!("Proof: Rec.2020"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => tr!("Off"),
            Self::Srgb => "sRGB",
            Self::DisplayP3 => "Display P3",
            Self::AdobeRgb => "Adobe RGB",
            Self::Rec2020 => "Rec. 2020",
        }
    }
}

/// CIE 1931 2-degree standard observer spectral locus `(x, y)` coordinates (380nm..700nm).
const CIE_SPECTRAL_LOCUS: [(f32, f32); 33] = [
    (0.1741, 0.0050),
    (0.1740, 0.0050),
    (0.1738, 0.0049),
    (0.1733, 0.0048),
    (0.1726, 0.0048),
    (0.1714, 0.0051),
    (0.1689, 0.0069),
    (0.1644, 0.0109),
    (0.1566, 0.0177),
    (0.1440, 0.0297),
    (0.1241, 0.0578),
    (0.0913, 0.1327),
    (0.0454, 0.2950),
    (0.0082, 0.5384),
    (0.0139, 0.7502),
    (0.0743, 0.8338),
    (0.1547, 0.8059),
    (0.2296, 0.7543),
    (0.3016, 0.6923),
    (0.3731, 0.6245),
    (0.4441, 0.5547),
    (0.5125, 0.4866),
    (0.5752, 0.4242),
    (0.6270, 0.3725),
    (0.6658, 0.3340),
    (0.6915, 0.3083),
    (0.7079, 0.2920),
    (0.7190, 0.2809),
    (0.7260, 0.2740),
    (0.7300, 0.2700),
    (0.7320, 0.2680),
    (0.7334, 0.2666),
    (0.7347, 0.2653),
];

/// Map CIE 1931 chromaticity `(cx, cy)` to pixel coordinates in a `(sw, sh)` scope buffer.
#[inline(always)]
fn cie_xy_to_pixel(cx: f32, cy: f32, sw: usize, sh: usize) -> (f32, f32) {
    let pad = 8.0f32;
    let usable_w = (sw as f32 - pad * 2.0).max(1.0);
    let usable_h = (sh as f32 - pad * 2.0).max(1.0);
    let px = pad + (cx / 0.78) * usable_w;
    let py = pad + (1.0 - (cy / 0.88)) * usable_h;
    (px, py)
}

/// Convert linear D65 RGB into CIE 1931 chromaticity `(x, y)`. Returns `None` for near-black.
#[inline(always)]
fn linear_srgb_to_cie_xy(r: f32, g: f32, b: f32) -> Option<(f32, f32)> {
    let x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;
    let sum = x + y + z;
    if sum <= 1e-4 {
        return None;
    }
    Some((x / sum, y / sum))
}

/// Draw a 1px crisp line segment onto a BGRA8 buffer using max-blending.
fn draw_scope_line(
    out: &mut [u8],
    sw: usize,
    sh: usize,
    p0: (f32, f32),
    p1: (f32, f32),
    r: u8,
    g: u8,
    b: u8,
) {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as usize;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = (p0.0 + dx * t).round() as isize;
        let y = (p0.1 + dy * t).round() as isize;
        if x >= 0 && x < sw as isize && y >= 0 && y < sh as isize {
            let o = ((y as usize) * sw + (x as usize)) * 4;
            out[o] = out[o].max(b);
            out[o + 1] = out[o + 1].max(g);
            out[o + 2] = out[o + 2].max(r);
        }
    }
}

/// Draw CIE 1931 spectral horseshoe, Rec.2020 / Display P3 / sRGB triangles, and D65 white point.
fn draw_cie_1931_overlay(out: &mut [u8], sw: usize, sh: usize) {
    for w in CIE_SPECTRAL_LOCUS.windows(2) {
        let p0 = cie_xy_to_pixel(w[0].0, w[0].1, sw, sh);
        let p1 = cie_xy_to_pixel(w[1].0, w[1].1, sw, sh);
        draw_scope_line(out, sw, sh, p0, p1, 66, 74, 92);
    }
    let first = cie_xy_to_pixel(CIE_SPECTRAL_LOCUS[0].0, CIE_SPECTRAL_LOCUS[0].1, sw, sh);
    let last = cie_xy_to_pixel(
        CIE_SPECTRAL_LOCUS[CIE_SPECTRAL_LOCUS.len() - 1].0,
        CIE_SPECTRAL_LOCUS[CIE_SPECTRAL_LOCUS.len() - 1].1,
        sw,
        sh,
    );
    draw_scope_line(out, sw, sh, last, first, 66, 74, 92);

    let draw_tri = |out: &mut [u8], pts: [(f32, f32); 3], r: u8, g: u8, b: u8| {
        let p0 = cie_xy_to_pixel(pts[0].0, pts[0].1, sw, sh);
        let p1 = cie_xy_to_pixel(pts[1].0, pts[1].1, sw, sh);
        let p2 = cie_xy_to_pixel(pts[2].0, pts[2].1, sw, sh);
        draw_scope_line(out, sw, sh, p0, p1, r, g, b);
        draw_scope_line(out, sw, sh, p1, p2, r, g, b);
        draw_scope_line(out, sw, sh, p2, p0, r, g, b);
    };

    // Rec. 2020 triangle (teal)
    draw_tri(out, [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)], 44, 134, 150);
    // Display P3 triangle (amber)
    draw_tri(out, [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)], 166, 120, 52);
    // sRGB / Rec. 709 triangle (crisp silver-white)
    draw_tri(out, [(0.640, 0.330), (0.300, 0.600), (0.150, 0.060)], 150, 156, 170);

    // D65 white point crosshair (0.3127, 0.3290)
    let (wx, wy) = cie_xy_to_pixel(0.3127, 0.3290, sw, sh);
    draw_scope_line(out, sw, sh, (wx - 3.0, wy), (wx + 3.0, wy), 210, 210, 220);
    draw_scope_line(out, sw, sh, (wx, wy - 3.0), (wx, wy + 3.0), 210, 210, 220);
}

/// Vertical / horizontal dynamic-range scale for live scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScopeScale {
    /// Classic 0–100% SDR (0–203 nits) gamma scale.
    #[default]
    Sdr,
    /// Split SDR (0–100% bottom 55%) + EDR Headroom (+1..+4 stops top 45%, up to ~3248 nits).
    HdrStops,
    /// SMPTE ST 2084 PQ perceptual scale (0–10,000 nits with ticks at 100 / 203 / 1000 / 4000 nits).
    HdrPqNits,
}

impl ScopeScale {
    pub const ALL: [Self; 3] = [Self::Sdr, Self::HdrStops, Self::HdrPqNits];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sdr => "SDR",
            Self::HdrStops => tr!("+Stops"),
            Self::HdrPqNits => tr!("PQ Nits"),
        }
    }
}

/// Summary HDR telemetry measured directly from the unclamped float32 linear buffer.
#[derive(Debug, Clone, Copy, Default)]
pub struct HdrStats {
    #[allow(dead_code)]
    pub peak_linear: f32,
    pub peak_stops: f32,
    pub peak_nits: f32,
    pub hdr_pixel_pct: f32,
}

impl HdrStats {
    pub fn from_linear(img: &LinearImage) -> Self {
        let pixel_count = (img.width as usize) * (img.height as usize);
        if pixel_count == 0 || img.pixels.len() < pixel_count * 3 {
            return Self::default();
        }
        let step = (pixel_count / 40_000).max(1);
        let mut peak = 0.0f32;
        let mut hdr_count = 0usize;
        let mut sampled = 0usize;
        let mut i = 0usize;
        while i < pixel_count {
            let o = i * 3;
            let m = img.pixels[o].max(img.pixels[o + 1]).max(img.pixels[o + 2]);
            if m > peak {
                peak = m;
            }
            if m > 1.01 {
                hdr_count += 1;
            }
            sampled += 1;
            i += step;
        }
        let peak_stops = if peak > 1.0 { peak.log2() } else { 0.0 };
        let peak_nits = (peak * 203.0).clamp(0.0, 10_000.0);
        let hdr_pixel_pct = if sampled > 0 {
            (hdr_count as f32 / sampled as f32) * 100.0
        } else {
            0.0
        };
        Self {
            peak_linear: peak,
            peak_stops,
            peak_nits,
            hdr_pixel_pct,
        }
    }
}

/// SMPTE ST 2084 PQ OETF: converts absolute luminance in nits (`0..=10000`) to `[0.0, 1.0]`.
#[inline(always)]
pub fn nits_to_pq(nits: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let y = (nits / 10_000.0).clamp(0.0, 1.0);
    if y <= 0.0 {
        return 0.0;
    }
    let ym1 = y.powf(M1);
    ((C1 + C2 * ym1) / (1.0 + C3 * ym1)).powf(M2).clamp(0.0, 1.0)
}

/// Map a linear float channel value (`1.0` = 203 nits SDR diffuse white) to normalized `[0, 1]`
/// scope coordinate according to `ScopeScale`.
#[inline(always)]
fn linear_to_scope_norm(val: f32, scale: ScopeScale) -> f32 {
    let v = val.max(0.0);
    match scale {
        ScopeScale::Sdr => linear_to_srgb_exact(v.min(1.0)),
        ScopeScale::HdrStops => {
            // Bottom 55% = SDR 0..100% (sRGB transfer); top 45% = +0..+4 stops above SDR white
            const SDR_SPLIT: f32 = 0.55;
            if v <= 1.0 {
                linear_to_srgb_exact(v) * SDR_SPLIT
            } else {
                let stops = (v.log2() / 4.0).clamp(0.0, 1.0);
                SDR_SPLIT + stops * (1.0 - SDR_SPLIT)
            }
        }
        ScopeScale::HdrPqNits => nits_to_pq(v * 203.0),
    }
}

/// Render an unclamped float32 linear HDR/SDR Waveform, RGB Parade, Vectorscope, or Histogram
/// directly from a `LinearImage` (`1.0` = SDR diffuse white 203 nits), with HDR graticules
/// and luminous HDR headroom trace highlighting above `1.0`.
pub fn render_hdr_scope_bgra8(
    linear: &LinearImage,
    mode: ScopeMode,
    scale: ScopeScale,
    hdr_headroom_stops: f32,
    scope_w: u32,
    scope_h: u32,
) -> Vec<u8> {
    let sw = scope_w as usize;
    let sh = scope_h as usize;
    let mut accum_r = vec![0u32; sw * sh];
    let mut accum_g = vec![0u32; sw * sh];
    let mut accum_b = vec![0u32; sw * sh];
    let mut accum_hdr = vec![0u32; sw * sh];

    let src_w = linear.width as usize;
    let src_h = linear.height as usize;

    if src_w > 0 && src_h > 0 && linear.pixels.len() >= src_w * src_h * 3 {
        let step_x = (src_w / sw).max(1);
        let step_y = (src_h / 140).max(1);

        match mode {
            ScopeMode::Waveform => {
                for sy in (0..src_h).step_by(step_y) {
                    let row_off = sy * src_w * 3;
                    for sx in (0..src_w).step_by(step_x) {
                        let o = row_off + sx * 3;
                        let (r, g, b) = (linear.pixels[o], linear.pixels[o + 1], linear.pixels[o + 2]);
                        let dx = ((sx * sw) / src_w).min(sw - 1);
                        let nr = linear_to_scope_norm(r, scale);
                        let ng = linear_to_scope_norm(g, scale);
                        let nb = linear_to_scope_norm(b, scale);
                        let yr = ((1.0 - nr) * (sh - 1) as f32).round().clamp(0.0, (sh - 1) as f32) as usize;
                        let yg = ((1.0 - ng) * (sh - 1) as f32).round().clamp(0.0, (sh - 1) as f32) as usize;
                        let yb = ((1.0 - nb) * (sh - 1) as f32).round().clamp(0.0, (sh - 1) as f32) as usize;

                        accum_r[yr * sw + dx] += 1;
                        accum_g[yg * sw + dx] += 1;
                        accum_b[yb * sw + dx] += 1;
                        if r > 1.01 {
                            accum_hdr[yr * sw + dx] += 1;
                        }
                        if g > 1.01 {
                            accum_hdr[yg * sw + dx] += 1;
                        }
                        if b > 1.01 {
                            accum_hdr[yb * sw + dx] += 1;
                        }
                    }
                }
            }
            ScopeMode::Parade => {
                let third = (sw / 3).max(1);
                for sy in (0..src_h).step_by(step_y) {
                    let row_off = sy * src_w * 3;
                    for sx in (0..src_w).step_by(step_x) {
                        let o = row_off + sx * 3;
                        let (r, g, b) = (linear.pixels[o], linear.pixels[o + 1], linear.pixels[o + 2]);
                        let col = ((sx * third) / src_w).min(third - 1);
                        let nr = linear_to_scope_norm(r, scale);
                        let ng = linear_to_scope_norm(g, scale);
                        let nb = linear_to_scope_norm(b, scale);
                        let yr = ((1.0 - nr) * (sh - 1) as f32).round().clamp(0.0, (sh - 1) as f32) as usize;
                        let yg = ((1.0 - ng) * (sh - 1) as f32).round().clamp(0.0, (sh - 1) as f32) as usize;
                        let yb = ((1.0 - nb) * (sh - 1) as f32).round().clamp(0.0, (sh - 1) as f32) as usize;

                        let x_r = col;
                        let x_g = (third + col).min(sw - 1);
                        let x_b = (2 * third + col).min(sw - 1);
                        accum_r[yr * sw + x_r] += 1;
                        accum_g[yg * sw + x_g] += 1;
                        accum_b[yb * sw + x_b] += 1;
                        if r > 1.01 {
                            accum_hdr[yr * sw + x_r] += 1;
                        }
                        if g > 1.01 {
                            accum_hdr[yg * sw + x_g] += 1;
                        }
                        if b > 1.01 {
                            accum_hdr[yb * sw + x_b] += 1;
                        }
                    }
                }
            }
            ScopeMode::Vectorscope => {
                let cx = sw as f32 * 0.5;
                let cy = sh as f32 * 0.5;
                let radius = (sw.min(sh) as f32 * 0.44).max(12.0);
                for sy in (0..src_h).step_by(step_y) {
                    let row_off = sy * src_w * 3;
                    for sx in (0..src_w).step_by(step_x) {
                        let o = row_off + sx * 3;
                        let (lr, lg, lb) =
                            (linear.pixels[o], linear.pixels[o + 1], linear.pixels[o + 2]);
                        let is_hdr_px = lr > 1.01 || lg > 1.01 || lb > 1.01;
                        // Perceptually map channels without clipping hue in HDR highlights
                        let (rf, gf, bf) = if scale == ScopeScale::Sdr {
                            (
                                linear_to_srgb_exact(lr.min(1.0)),
                                linear_to_srgb_exact(lg.min(1.0)),
                                linear_to_srgb_exact(lb.min(1.0)),
                            )
                        } else {
                            (
                                nits_to_pq(lr * 203.0),
                                nits_to_pq(lg * 203.0),
                                nits_to_pq(lb * 203.0),
                            )
                        };
                        let y = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
                        let cb = (bf - y) / 1.8556;
                        let cr = (rf - y) / 1.5748;
                        let px = (cx + cb * radius * 1.9).round() as isize;
                        let py = (cy - cr * radius * 1.9).round() as isize;
                        if px >= 0 && px < sw as isize && py >= 0 && py < sh as isize {
                            let idx_s = (py as usize) * sw + (px as usize);
                            accum_r[idx_s] += (rf * 2.0) as u32 + 1;
                            accum_g[idx_s] += (gf * 2.0) as u32 + 1;
                            accum_b[idx_s] += (bf * 2.0) as u32 + 1;
                            if is_hdr_px {
                                accum_hdr[idx_s] += 2;
                            }
                        }
                    }
                }
            }
            ScopeMode::Chromaticity => {
                for sy in (0..src_h).step_by(step_y) {
                    let row_off = sy * src_w * 3;
                    for sx in (0..src_w).step_by(step_x) {
                        let o = row_off + sx * 3;
                        let (lr, lg, lb) =
                            (linear.pixels[o], linear.pixels[o + 1], linear.pixels[o + 2]);
                        let is_hdr_px = lr > 1.01 || lg > 1.01 || lb > 1.01;
                        let Some((cx, cy)) = linear_srgb_to_cie_xy(lr, lg, lb) else {
                            continue;
                        };
                        let (px_f, py_f) = cie_xy_to_pixel(cx, cy, sw, sh);
                        let px = px_f.round() as isize;
                        let py = py_f.round() as isize;
                        if px >= 0 && px < sw as isize && py >= 0 && py < sh as isize {
                            let idx_s = (py as usize) * sw + (px as usize);
                            let peak = lr.max(lg).max(lb).max(1e-4);
                            let nr = (lr / peak).clamp(0.0, 1.0);
                            let ng = (lg / peak).clamp(0.0, 1.0);
                            let nb = (lb / peak).clamp(0.0, 1.0);
                            accum_r[idx_s] += (nr * 3.0) as u32 + 1;
                            accum_g[idx_s] += (ng * 3.0) as u32 + 1;
                            accum_b[idx_s] += (nb * 3.0) as u32 + 1;
                            if is_hdr_px {
                                accum_hdr[idx_s] += 2;
                            }
                        }
                    }
                }
            }
            ScopeMode::Histogram => {
                let mut hr = vec![0u32; sw];
                let mut hg = vec![0u32; sw];
                let mut hb = vec![0u32; sw];
                for sy in (0..src_h).step_by(step_y) {
                    let row_off = sy * src_w * 3;
                    for sx in (0..src_w).step_by(step_x) {
                        let o = row_off + sx * 3;
                        let br = ((linear_to_scope_norm(linear.pixels[o], scale) * (sw - 1) as f32)
                            .round()
                            .clamp(0.0, (sw - 1) as f32)) as usize;
                        let bg = ((linear_to_scope_norm(linear.pixels[o + 1], scale) * (sw - 1) as f32)
                            .round()
                            .clamp(0.0, (sw - 1) as f32)) as usize;
                        let bb = ((linear_to_scope_norm(linear.pixels[o + 2], scale) * (sw - 1) as f32)
                            .round()
                            .clamp(0.0, (sw - 1) as f32)) as usize;
                        hr[br] += 1;
                        hg[bg] += 1;
                        hb[bb] += 1;
                    }
                }
                // Ignore extreme 0 / max spike bins when scaling histogram height
                let max_c = hr[1..sw.saturating_sub(1)]
                    .iter()
                    .chain(hg[1..sw.saturating_sub(1)].iter())
                    .chain(hb[1..sw.saturating_sub(1)].iter())
                    .copied()
                    .max()
                    .or_else(|| hr.iter().chain(hg.iter()).chain(hb.iter()).copied().max())
                    .unwrap_or(1)
                    .max(1) as f32;
                let sdr_x = (linear_to_scope_norm(1.0, scale) * (sw - 1) as f32).round() as usize;
                for x in 0..sw {
                    let yr = ((hr[x] as f32 / max_c).min(1.0).powf(0.7) * (sh - 2) as f32) as usize;
                    let yg = ((hg[x] as f32 / max_c).min(1.0).powf(0.7) * (sh - 2) as f32) as usize;
                    let yb = ((hb[x] as f32 / max_c).min(1.0).powf(0.7) * (sh - 2) as f32) as usize;
                    let in_hdr_zone = scale != ScopeScale::Sdr && x > sdr_x;
                    for y in 0..sh {
                        let from_bot = sh - 1 - y;
                        let idx_s = y * sw + x;
                        if from_bot <= yr {
                            accum_r[idx_s] = 4;
                        }
                        if from_bot <= yg {
                            accum_g[idx_s] = 4;
                        }
                        if from_bot <= yb {
                            accum_b[idx_s] = 4;
                        }
                        if in_hdr_zone && (from_bot <= yr || from_bot <= yg || from_bot <= yb) {
                            accum_hdr[idx_s] = 2;
                        }
                    }
                }
            }
        }
    }

    // Compute graticule positions for HDR/SDR reference lines
    let sdr_line_norm = linear_to_scope_norm(1.0, scale);
    let sdr_line_y = ((1.0 - sdr_line_norm) * (sh - 1) as f32).round() as usize;
    let sdr_line_x = (sdr_line_norm * (sw - 1) as f32).round() as usize;

    let headroom_linear = 2.0f32.powf(hdr_headroom_stops.clamp(0.5, 4.0));
    let headroom_norm = linear_to_scope_norm(headroom_linear, scale);
    let headroom_y = ((1.0 - headroom_norm) * (sh - 1) as f32).round() as usize;
    let headroom_x = (headroom_norm * (sw - 1) as f32).round() as usize;

    // Precompute horizontal tick rows for Waveform/Parade
    let tick_rows: Vec<usize> = match scale {
        ScopeScale::Sdr => vec![sh / 4, sh / 2, (sh * 3) / 4],
        ScopeScale::HdrStops => {
            // 50% SDR + +1, +2, +3 stops
            [0.214f32, 2.0, 4.0, 8.0]
                .into_iter()
                .map(|v| ((1.0 - linear_to_scope_norm(v, scale)) * (sh - 1) as f32).round() as usize)
                .collect()
        }
        ScopeScale::HdrPqNits => {
            // 100 nits, 1000 nits, 4000 nits (203 nits is drawn as the amber SDR white line)
            [100.0f32, 1000.0, 4000.0]
                .into_iter()
                .map(|n| ((1.0 - nits_to_pq(n)) * (sh - 1) as f32).round() as usize)
                .collect()
        }
    };

    let mut out = vec![0u8; sw * sh * 4];
    let gain = if mode == ScopeMode::Histogram {
        56.0f32
    } else if matches!(mode, ScopeMode::Vectorscope | ScopeMode::Chromaticity) {
        65.0f32
    } else {
        80.0f32
    };
    let v_cx = sw as f32 * 0.5;
    let v_cy = sh as f32 * 0.5;
    let v_rad = (sw.min(sh) as f32 * 0.44).max(12.0);
    let is_2d_scope = matches!(mode, ScopeMode::Vectorscope | ScopeMode::Chromaticity);

    for y in 0..sh {
        let is_tick_row = tick_rows.contains(&y);
        let is_sdr_row = scale != ScopeScale::Sdr && mode != ScopeMode::Histogram && !is_2d_scope && y == sdr_line_y;
        let is_headroom_row = scale != ScopeScale::Sdr && mode != ScopeMode::Histogram && !is_2d_scope && y == headroom_y;
        let in_hdr_band_y = scale != ScopeScale::Sdr && mode != ScopeMode::Histogram && !is_2d_scope && y < sdr_line_y;

        for x in 0..sw {
            let idx = y * sw + x;
            let o = idx * 4;
            let ar = accum_r[idx];
            let ag = accum_g[idx];
            let ab = accum_b[idx];
            let mut r = if ar > 0 {
                ((ar as f32).ln_1p() * gain).min(255.0) as u8
            } else {
                0
            };
            let mut g = if ag > 0 {
                ((ag as f32).ln_1p() * gain).min(255.0) as u8
            } else {
                0
            };
            let mut b = if ab > 0 {
                ((ab as f32).ln_1p() * gain).min(255.0) as u8
            } else {
                0
            };

            // Give HDR headroom traces (> 203 nits) a crisp bright cyan/gold boost so they pop
            if scale != ScopeScale::Sdr && accum_hdr[idx] > 0 {
                let hboost = ((accum_hdr[idx] as f32).ln_1p() * 44.0).min(110.0) as u8;
                r = r.saturating_add(hboost / 2);
                g = g.saturating_add(hboost);
                b = b.saturating_add(hboost);
            }

            let mut bg_r: u8 = 14;
            let mut bg_g: u8 = 14;
            let mut bg_b: u8 = 16;

            // Subtle tinted HDR headroom background zone above 100% SDR (or right of SDR in Histogram)
            if in_hdr_band_y || (mode == ScopeMode::Histogram && scale != ScopeScale::Sdr && x > sdr_line_x) {
                bg_r = 16;
                bg_g = 22;
                bg_b = 30;
            }

            if mode == ScopeMode::Vectorscope {
                let dx = x as f32 - v_cx;
                let dy = y as f32 - v_cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dx.abs() < 0.8
                    || dy.abs() < 0.8
                    || (dist - v_rad).abs() < 1.0
                    || (dist - v_rad * 0.5).abs() < 0.8
                {
                    bg_r = 34;
                    bg_g = 34;
                    bg_b = 40;
                }
                if dx < 0.0 && dy < 0.0 && dist <= v_rad && (dy - dx * 1.45).abs() < 0.9 {
                    bg_r = 56;
                    bg_g = 46;
                    bg_b = 34;
                }
            } else if mode == ScopeMode::Chromaticity {
                // Dark neutral base; CIE horseshoe & gamut triangles are overlaid after the loop
            } else if mode == ScopeMode::Histogram {
                if scale != ScopeScale::Sdr && x == sdr_line_x {
                    bg_r = 180;
                    bg_g = 126;
                    bg_b = 42;
                } else if scale != ScopeScale::Sdr && x == headroom_x && (y % 4 < 2) {
                    bg_r = 56;
                    bg_g = 152;
                    bg_b = 200;
                } else if x == sw / 4 || x == sw / 2 || x == (sw * 3) / 4 {
                    bg_r = 26;
                    bg_g = 26;
                    bg_b = 30;
                }
            } else {
                if is_sdr_row {
                    // Amber SDR Reference White line (100% / 203 nits)
                    bg_r = 188;
                    bg_g = 128;
                    bg_b = 44;
                } else if is_headroom_row && (x % 6 < 3) {
                    // Dashed cyan line at target HDR headroom ceiling
                    bg_r = 56;
                    bg_g = 168;
                    bg_b = 216;
                } else if is_tick_row {
                    bg_r = 28;
                    bg_g = 30;
                    bg_b = 36;
                }
                if mode == ScopeMode::Parade && (x == sw / 3 || x == (sw * 2) / 3) {
                    bg_r = 36;
                    bg_g = 36;
                    bg_b = 42;
                }
            }

            out[o] = b.max(bg_b);
            out[o + 1] = g.max(bg_g);
            out[o + 2] = r.max(bg_r);
            out[o + 3] = 255;
        }
    }
    if mode == ScopeMode::Chromaticity {
        draw_cie_1931_overlay(&mut out, sw, sh);
    }
    out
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
            ScopeMode::Vectorscope => {
                // Standard Rec.709 Cb/Cr vectorscope centered at (cx, cy)
                let cx = sw as f32 * 0.5;
                let cy = sh as f32 * 0.5;
                let radius = (sw.min(sh) as f32 * 0.45).max(8.0);
                for sy in (0..src_h as usize).step_by(step_y) {
                    let row_off = sy * src_w as usize * 4;
                    for sx in (0..src_w as usize).step_by(step_x) {
                        let idx = row_off + sx * 4;
                        let bf = src_bgra[idx] as f32 / 255.0;
                        let gf = src_bgra[idx + 1] as f32 / 255.0;
                        let rf = src_bgra[idx + 2] as f32 / 255.0;
                        let y_luma = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
                        let cb = (bf - y_luma) * 0.5389; // -0.5..0.5
                        let cr = (rf - y_luma) * 0.6350; // -0.5..0.5
                        let px = (cx + cb * 2.0 * radius).round() as isize;
                        let py = (cy - cr * 2.0 * radius).round() as isize;
                        if px >= 0 && px < sw as isize && py >= 0 && py < sh as isize {
                            let i = (py as usize) * sw + (px as usize);
                            accum_r[i] += (rf * 3.0).ceil() as u32;
                            accum_g[i] += (gf * 3.0).ceil() as u32;
                            accum_b[i] += (bf * 3.0).ceil() as u32;
                        }
                    }
                }
            }
            ScopeMode::Chromaticity => {
                let to_lin = srgb_u8_to_linear_lut();
                for sy in (0..src_h as usize).step_by(step_y) {
                    let row_off = sy * src_w as usize * 4;
                    for sx in (0..src_w as usize).step_by(step_x) {
                        let idx = row_off + sx * 4;
                        let lb = to_lin[src_bgra[idx] as usize];
                        let lg = to_lin[src_bgra[idx + 1] as usize];
                        let lr = to_lin[src_bgra[idx + 2] as usize];
                        let Some((cx, cy)) = linear_srgb_to_cie_xy(lr, lg, lb) else {
                            continue;
                        };
                        let (px_f, py_f) = cie_xy_to_pixel(cx, cy, sw, sh);
                        let px = px_f.round() as isize;
                        let py = py_f.round() as isize;
                        if px >= 0 && px < sw as isize && py >= 0 && py < sh as isize {
                            let i = (py as usize) * sw + (px as usize);
                            let peak = lr.max(lg).max(lb).max(1e-4);
                            accum_r[i] += ((lr / peak) * 3.0).ceil() as u32;
                            accum_g[i] += ((lg / peak) * 3.0).ceil() as u32;
                            accum_b[i] += ((lb / peak) * 3.0).ceil() as u32;
                        }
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
    let cx = sw as f32 * 0.5;
    let cy = sh as f32 * 0.5;
    let v_rad = (sw.min(sh) as f32 * 0.45).max(8.0);
    for y in 0..sh {
        let is_graticule = if mode == ScopeMode::Vectorscope {
            let dx = y as f32 - cy;
            dx.abs() < 0.75
        } else if mode == ScopeMode::Chromaticity {
            false
        } else {
            y == 0 || y == sh / 4 || y == sh / 2 || y == (3 * sh) / 4 || y == sh - 1
        };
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

            let mut bg = if is_graticule { 30u8 } else { 14u8 };
            if mode == ScopeMode::Vectorscope {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dx.abs() < 0.75
                    || (dist - v_rad).abs() < 0.9
                    || (dist - v_rad * 0.5).abs() < 0.8
                {
                    bg = 32;
                }
                // Skin-tone I-line (approx 123° in Cb/Cr plane -> upper-left quadrant)
                if dx < 0.0 && dy < 0.0 && dist <= v_rad {
                    let expected_dy = dx * 1.45;
                    if (dy - expected_dy).abs() < 0.9 {
                        bg = 48;
                    }
                }
            }
            out[o] = b.max(bg);
            out[o + 1] = g.max(bg);
            out[o + 2] = r.max(bg);
            out[o + 3] = 255;
        }
    }

    if mode == ScopeMode::Chromaticity {
        draw_cie_1931_overlay(&mut out, sw, sh);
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
        let lut = srgb_u16_to_linear_lut();
        let mut pixels = vec![0.0f32; rgb16.len()];
        pixels
            .par_chunks_mut(4096 * 3)
            .zip(rgb16.par_chunks(4096 * 3))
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

    pub fn rotated_quarter_turns(&self, turns: u8) -> Self {
        let w = self.width as usize;
        let h = self.height as usize;
        match turns % 4 {
            0 => self.clone(),
            1 => {
                // 90° clockwise (parallel by output row ny = x, nx = h - 1 - y)
                let mut out = vec![0.0f32; w * h * 3];
                out.par_chunks_mut(h * 3)
                    .enumerate()
                    .for_each(|(ny, row)| {
                        let x = ny;
                        for nx in 0..h {
                            let y = h - 1 - nx;
                            let src = (y * w + x) * 3;
                            let dst = nx * 3;
                            row[dst..dst + 3].copy_from_slice(&self.pixels[src..src + 3]);
                        }
                    });
                Self::new(self.height, self.width, out)
            }
            2 => {
                // 180°
                let mut out = vec![0.0f32; w * h * 3];
                out.par_chunks_mut(w * 3)
                    .enumerate()
                    .for_each(|(ny, row)| {
                        let y = h - 1 - ny;
                        for nx in 0..w {
                            let x = w - 1 - nx;
                            let src = (y * w + x) * 3;
                            let dst = nx * 3;
                            row[dst..dst + 3].copy_from_slice(&self.pixels[src..src + 3]);
                        }
                    });
                Self::new(self.width, self.height, out)
            }
            _ => {
                // 270° clockwise (ny = w - 1 - x, nx = y)
                let mut out = vec![0.0f32; w * h * 3];
                out.par_chunks_mut(h * 3)
                    .enumerate()
                    .for_each(|(ny, row)| {
                        let x = w - 1 - ny;
                        for nx in 0..h {
                            let y = nx;
                            let src = (y * w + x) * 3;
                            let dst = nx * 3;
                            row[dst..dst + 3].copy_from_slice(&self.pixels[src..src + 3]);
                        }
                    });
                Self::new(self.height, self.width, out)
            }
        }
    }

    pub fn flipped(&self, flip_h: bool, flip_v: bool) -> Self {
        if !flip_h && !flip_v {
            return self.clone();
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let mut out = vec![0.0f32; w * h * 3];
        out.par_chunks_mut(w * 3)
            .enumerate()
            .for_each(|(ny, row)| {
                let sy = if flip_v { h - 1 - ny } else { ny };
                let src_row = sy * w * 3;
                for nx in 0..w {
                    let sx = if flip_h { w - 1 - nx } else { nx };
                    let src = src_row + sx * 3;
                    let dst = nx * 3;
                    row[dst..dst + 3].copy_from_slice(&self.pixels[src..src + 3]);
                }
            });
        Self::new(self.width, self.height, out)
    }

    /// Arbitrary angle straighten (`-45°..=45°`) with automatic inscribed-rectangle zoom-to-fill
    /// (matching Lightroom / ACR / SwiftUI Straighten behavior without black corner wedges).
    pub fn straightened(&self, degrees: f32) -> Self {
        if degrees.abs() < 0.01 || self.width < 2 || self.height < 2 {
            return self.clone();
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let wf = w as f32;
        let hf = h as f32;
        let rad = degrees.to_radians();
        let cos_a = rad.cos();
        let sin_a = rad.sin();
        let abs_cos = cos_a.abs();
        let abs_sin = sin_a.abs();

        // Inscribed rectangle scale factor so all 4 output corners stay inside original bounds
        let aspect = wf / hf;
        let scale_w = abs_cos + abs_sin / aspect;
        let scale_h = abs_cos + abs_sin * aspect;
        let inv_zoom = 1.0 / scale_w.max(scale_h).max(1.0);

        let cx = (wf - 1.0) * 0.5;
        let cy = (hf - 1.0) * 0.5;
        let max_x = (w - 1) as f32;
        let max_y = (h - 1) as f32;

        let mut out = vec![0.0f32; w * h * 3];
        out.par_chunks_mut(w * 3)
            .enumerate()
            .for_each(|(ny, row)| {
                let dy = (ny as f32 - cy) * inv_zoom;
                for nx in 0..w {
                    let dx = (nx as f32 - cx) * inv_zoom;
                    // Inverse rotation to sample source
                    let sx = (cx + dx * cos_a + dy * sin_a).clamp(0.0, max_x);
                    let sy = (cy - dx * sin_a + dy * cos_a).clamp(0.0, max_y);

                    let x0 = sx.floor() as usize;
                    let y0 = sy.floor() as usize;
                    let x1 = (x0 + 1).min(w - 1);
                    let y1 = (y0 + 1).min(h - 1);
                    let fx = sx - x0 as f32;
                    let fy = sy - y0 as f32;

                    let i00 = (y0 * w + x0) * 3;
                    let i10 = (y0 * w + x1) * 3;
                    let i01 = (y1 * w + x0) * 3;
                    let i11 = (y1 * w + x1) * 3;

                    let w00 = (1.0 - fx) * (1.0 - fy);
                    let w10 = fx * (1.0 - fy);
                    let w01 = (1.0 - fx) * fy;
                    let w11 = fx * fy;

                    let dst = nx * 3;
                    for c in 0..3 {
                        row[dst + c] = self.pixels[i00 + c] * w00
                            + self.pixels[i10 + c] * w10
                            + self.pixels[i01 + c] * w01
                            + self.pixels[i11 + c] * w11;
                    }
                }
            });

        Self::new(self.width, self.height, out)
    }

    /// Sample average linear RGB in a small 5×5 neighborhood at normalized `(nx, ny)` for WB Eyedropper.
    pub fn sample_linear_rgb(&self, nx: f32, ny: f32) -> (f32, f32, f32) {
        if self.width == 0 || self.height == 0 {
            return (0.18, 0.18, 0.18);
        }
        let cx = ((nx.clamp(0.0, 1.0) * (self.width - 1) as f32).round() as isize)
            .clamp(0, self.width as isize - 1);
        let cy = ((ny.clamp(0.0, 1.0) * (self.height - 1) as f32).round() as isize)
            .clamp(0, self.height as isize - 1);
        let (mut sr, mut sg, mut sb, mut cnt) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for dy in -2..=2 {
            let y = (cy + dy).clamp(0, self.height as isize - 1) as usize;
            for dx in -2..=2 {
                let x = (cx + dx).clamp(0, self.width as isize - 1) as usize;
                let idx = (y * self.width as usize + x) * 3;
                sr += self.pixels[idx];
                sg += self.pixels[idx + 1];
                sb += self.pixels[idx + 2];
                cnt += 1.0;
            }
        }
        (sr / cnt, sg / cnt, sb / cnt)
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
}

/// Output of algorithmic face-aware Auto Draft analysis.
#[derive(Debug, Clone)]
pub struct AutoDraftResult {
    pub settings: EditSettings,
    /// True when extreme exposure/highlight clipping or ambiguous cast suggests manual review.
    pub is_unsure: bool,
    /// Primary detected face bounding-box coverage as fraction of image area (`0.0..=1.0`).
    #[allow(dead_code)]
    pub primary_face_area_fraction: f32,
    /// Short diagnostic summary for status/activity log.
    pub summary: String,
}

impl LinearImage {
    /// Analyze linear-light luminance percentiles (wrapper around `compute_auto_draft` without face hints).
    #[allow(dead_code)]
    pub fn compute_auto_tone(&self, base: EditSettings) -> EditSettings {
        self.compute_auto_draft(base, &[]).settings
    }

    /// Algorithmic, face-aware Auto Draft (mirroring upstream SwiftUI `AutoDevelopDraftService`):
    /// - Prioritizes prominent portrait faces (`>= 6%` frame area, ramping to full close-up priority
    ///   at `>= 10%`) over bright background lights while strictly enforcing face highlight protection.
    /// - Refines White Balance Tint using BT.709 vectorscope skin-tone alignment (`123°` skin corridor)
    ///   with neutral-surface guards so arena/LED green casts correct cleanly without swinging neutral walls.
    /// - Uses expanded `Blacks` budget (`±15`), black-floor guarded shadow lift, and post-tone Contrast recovery.
    /// - Respects privacy: skips face-skin WB sampling whenever active redactions exist on the photo.
    pub fn compute_auto_draft(
        &self,
        base: EditSettings,
        face_boxes: &[(f32, f32, f32, f32)],
    ) -> AutoDraftResult {
        let total = (self.width as usize) * (self.height as usize);
        if total == 0 {
            return AutoDraftResult {
                settings: base,
                is_unsure: false,
                primary_face_area_fraction: 0.0,
                summary: "Auto Draft: empty image".to_string(),
            };
        }

        let has_active_redaction = !base.redactions.is_empty()
            || base.anonymizer.is_some()
            || base.layers.iter().any(|l| l.is_active_anonymizer());

        // 1. Sample global luminance & neutral-surface chromaticity
        let step = (total / 12_288).max(1);
        let mut lumas = Vec::with_capacity(total / step + 1);
        let mut neutral_r = 0.0f64;
        let mut neutral_g = 0.0f64;
        let mut neutral_b = 0.0f64;
        let mut neutral_cnt = 0usize;

        for i in (0..total).step_by(step) {
            let o = i * 3;
            let r = self.pixels[o].max(0.0);
            let g = self.pixels[o + 1].max(0.0);
            let b = self.pixels[o + 2].max(0.0);
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            lumas.push(l);

            // Near-neutral midtone/highlight samples (exclude clipped highlights & crushed shadows)
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            if l > 0.08 && max_c < 0.88 && max_c > 1e-4 {
                let sat = (max_c - min_c) / max_c;
                if sat < 0.18 {
                    neutral_r += r as f64;
                    neutral_g += g as f64;
                    neutral_b += b as f64;
                    neutral_cnt += 1;
                }
            }
        }
        lumas.sort_by(|a, b| a.total_cmp(b));
        let pct_of = |vals: &[f32], p: f32| -> f32 {
            if vals.is_empty() {
                return 0.0;
            }
            let idx = ((vals.len() - 1) as f32 * p).round() as usize;
            vals[idx.min(vals.len() - 1)]
        };

        let p02 = pct_of(&lumas, 0.02);
        let p50 = pct_of(&lumas, 0.50).max(1e-4);
        let p98 = pct_of(&lumas, 0.98).max(1e-4);
        let p99 = pct_of(&lumas, 0.99).max(1e-4);

        // 2. Sample primary & secondary face regions (inner 60% skin core of each face box)
        let mut primary_face_area = 0.0f32;
        let mut face_lumas = Vec::new();
        let mut skin_r_sum = 0.0f64;
        let mut skin_g_sum = 0.0f64;
        let mut skin_b_sum = 0.0f64;
        let mut skin_cnt = 0usize;

        if !has_active_redaction {
            let w_usize = self.width as usize;
            let h_usize = self.height as usize;
            for &(fx, fy, fw, fh) in face_boxes {
                let area = (fw.clamp(0.0, 1.0) * fh.clamp(0.0, 1.0)).max(0.0);
                if area < 0.002 {
                    continue;
                }
                if area > primary_face_area {
                    primary_face_area = area;
                }
                // Inner 60% avoids hair/background edges
                let ix0 = (((fx + fw * 0.2) * self.width as f32).floor() as usize).min(w_usize.saturating_sub(1));
                let iy0 = (((fy + fh * 0.2) * self.height as f32).floor() as usize).min(h_usize.saturating_sub(1));
                let ix1 = (((fx + fw * 0.8) * self.width as f32).ceil() as usize).clamp(ix0 + 1, w_usize);
                let iy1 = (((fy + fh * 0.8) * self.height as f32).ceil() as usize).clamp(iy0 + 1, h_usize);
                let f_stride = (((ix1 - ix0) * (iy1 - iy0)) / 1024).max(1);
                let mut idx_in_box = 0usize;
                for y in iy0..iy1 {
                    let row = y * w_usize;
                    for x in ix0..ix1 {
                        if idx_in_box % f_stride == 0 {
                            let o = (row + x) * 3;
                            let r = self.pixels[o].max(0.0);
                            let g = self.pixels[o + 1].max(0.0);
                            let b = self.pixels[o + 2].max(0.0);
                            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                            face_lumas.push(l);
                            if l > 0.03 && r.max(g).max(b) < 0.90 {
                                skin_r_sum += r as f64;
                                skin_g_sum += g as f64;
                                skin_b_sum += b as f64;
                                skin_cnt += 1;
                            }
                        }
                        idx_in_box += 1;
                    }
                }
            }
        }
        face_lumas.sort_by(|a, b| a.total_cmp(b));

        // 3. Solve Exposure: blend global median with prominent-face exposure priority
        let global_desired_exp = (0.18 / p50).log2().clamp(-1.8, 1.8);
        let global_safe_exp = (0.92 / p98).log2().clamp(-2.0, 2.0);
        let mut exposure = global_desired_exp.min(global_safe_exp + 0.35);

        let mut face_p50_opt = None;
        let mut face_p95_opt = None;
        if face_lumas.len() >= 16 {
            let fp50 = pct_of(&face_lumas, 0.50).max(1e-4);
            let fp95 = pct_of(&face_lumas, 0.95).max(1e-4);
            face_p50_opt = Some(fp50);
            face_p95_opt = Some(fp95);

            // Target mid-bright skin linear luma ~0.24 while strictly protecting face highlights (<= 0.82)
            let face_desired_exp = (0.24 / fp50).log2().clamp(-1.8, 2.0);
            let face_highlight_cap = (0.82 / fp95).log2().clamp(-2.0, 2.0);
            let face_target_exp = face_desired_exp.min(face_highlight_cap);

            // Prominent portrait faces (>=6% frame area, ramping to full priority at >=10%) or
            // faces in dark rooms with isolated bright lights get strong priority over global p98
            let close_up_weight = ((primary_face_area - 0.06) / 0.04).clamp(0.0, 1.0);
            let dark_room_backlit = p50 < 0.08 && p98 > 0.70;
            let face_weight = if dark_room_backlit {
                0.78_f32.max(close_up_weight)
            } else {
                0.35 + 0.55 * close_up_weight
            };

            let blended = exposure * (1.0 - face_weight) + face_target_exp * face_weight;
            // Enforce face highlight safety and mild global safety when not close-up
            let bg_headroom_slack = 0.35 + 0.75 * close_up_weight;
            exposure = blended
                .min(face_highlight_cap)
                .min(global_safe_exp + bg_headroom_slack);
        }
        exposure = (exposure.clamp(-1.8, 1.8) * 100.0).round() / 100.0;

        let exp_mult = 2.0f32.powf(exposure);
        let adj_p02 = p02 * exp_mult;
        let adj_p50 = p50 * exp_mult;
        let adj_p98 = p98 * exp_mult;
        let adj_p99 = p99 * exp_mult;

        // 4. Highlights, Shadows (with black-floor guard), Whites, Blacks (±15), Contrast recovery
        let highlights = if adj_p98 > 0.85 || adj_p99 > 0.96 {
            let excess = (adj_p98 - 0.82).max((adj_p99 - 0.92) * 0.75);
            (-(excess * 95.0)).clamp(-40.0, 0.0).round()
        } else {
            0.0
        };

        let mut shadows = if let Some(fp50) = face_p50_opt {
            let adj_face = fp50 * exp_mult;
            if adj_face < 0.19 {
                ((0.20 - adj_face) * 210.0).clamp(6.0, 38.0).round()
            } else if adj_p02 < 0.025 && adj_p50 < 0.16 {
                16.0
            } else {
                4.0
            }
        } else if adj_p02 < 0.025 && adj_p50 < 0.16 {
            22.0
        } else if adj_p02 < 0.04 {
            10.0
        } else {
            0.0
        };
        // Black-floor guard: avoid lifting shadows into milky gray when p02 is already elevated
        if adj_p02 > 0.055 {
            shadows = shadows.min(8.0);
        }

        let whites = if adj_p98 < 0.74 {
            ((0.82 - adj_p98) * 55.0).clamp(0.0, 15.0).round()
        } else {
            0.0
        };

        // Expanded Blacks budget (±15)
        let blacks = if adj_p02 > 0.032 {
            (-((adj_p02 - 0.018) * 240.0)).clamp(-15.0, 0.0).round()
        } else if adj_p02 < 0.004 && adj_p50 < 0.12 {
            ((0.008 - adj_p02) * 900.0).clamp(0.0, 10.0).round()
        } else {
            0.0
        };

        // Post-Highlights/Shadows Contrast recovery
        let dynamic_span = adj_p98 - adj_p02;
        let tone_flattening = (highlights.abs() + shadows.abs()) * 0.14;
        let contrast = if dynamic_span < 0.55 {
            (10.0 + tone_flattening).clamp(6.0, 20.0).round()
        } else {
            (4.0 + tone_flattening * 0.6).clamp(0.0, 14.0).round()
        };

        // 5. Damped White Balance + Face-Guided BT.709 Vectorscope Skin-Tone Tint (123° corridor)
        let mut temperature = base.temperature;
        let mut tint = base.tint;
        let mut neutral_tint_guard = 0.0f32;

        if neutral_cnt >= 24 {
            let nr = (neutral_r / neutral_cnt as f64) as f32;
            let ng = (neutral_g / neutral_cnt as f64) as f32;
            let nb = (neutral_b / neutral_cnt as f64) as f32;
            let (wb_temp, wb_tint) = compute_wb_from_neutral_rgb(nr, ng, nb);
            neutral_tint_guard = wb_tint;
            // Damped neutral WB prior so cool/magenta casts correct cleanly without over-shooting
            let prior_weight = if skin_cnt >= 24 { 0.35 } else { 0.55 };
            temperature = (base.temperature + wb_temp * prior_weight).clamp(-35.0, 35.0).round();
            tint = (base.tint + wb_tint * prior_weight).clamp(-25.0, 25.0).round();
        }

        if skin_cnt >= 24 {
            // Evaluate mean skin pixel in sRGB -> BT.709 Cb/Cr vectorscope angle
            let sr = (skin_r_sum / skin_cnt as f64) as f32 * exp_mult;
            let sg = (skin_g_sum / skin_cnt as f64) as f32 * exp_mult;
            let sb = (skin_b_sum / skin_cnt as f64) as f32 * exp_mult;
            let to_srgb = |c: f32| c.clamp(0.0, 1.0).powf(1.0 / 2.2);
            let (rs, gs, bs) = (to_srgb(sr), to_srgb(sg), to_srgb(sb));
            // BT.709 Cb (U) and Cr (V)
            let cb = -0.1146 * rs - 0.3854 * gs + 0.5000 * bs;
            let cr = 0.5000 * rs - 0.4542 * gs - 0.0458 * bs;
            let chroma = (cb * cb + cr * cr).sqrt();
            if chroma > 0.03 {
                // Vectorscope angle: 0° = +Cb (Blue), 90° = +Cr (Red), skin-tone line ≈ 123°
                let mut angle_deg = cr.atan2(cb).to_degrees();
                if angle_deg < 0.0 {
                    angle_deg += 360.0;
                }
                let delta_deg = angle_deg - 123.0;
                // Refine if skin hue sits plausibly near the skin corridor (58°..188°, covering
                // strong green stadium/LED casts as well as warm/magenta casts)
                if delta_deg.abs() < 65.0 {
                    // Angle > 123° leans yellow-green -> positive magenta tint; < 123° leans magenta -> negative green tint
                    let mut skin_tint_delta = (delta_deg * 0.55).clamp(-18.0, 18.0);
                    // Neutral-surface guard: don't push strongly opposite to verified neutral surfaces
                    if neutral_cnt >= 40
                        && neutral_tint_guard.abs() > 3.0
                        && skin_tint_delta.signum() != neutral_tint_guard.signum()
                    {
                        skin_tint_delta *= 0.35;
                    }
                    tint = (tint + skin_tint_delta).clamp(-25.0, 25.0).round();
                }
            }
        }

        // Standard Develop controls only (no Vibrance inflation; subtle bounded Saturation ±10)
        let saturation = if base.saturation.abs() < 0.5 {
            if dynamic_span < 0.48 { 6.0 } else { 3.0 }
        } else {
            base.saturation
        };

        // Flag unsure images for photographer review (extreme exposure shift, heavy clipping, or
        // large face highlight conflict)
        let face_hot = face_p95_opt
            .map(|fp95| fp95 * exp_mult > 0.88)
            .unwrap_or(false);
        let is_unsure = exposure.abs() >= 1.55 || adj_p99 > 1.35 || p50 < 0.015 || face_hot;

        let summary = if primary_face_area > 0.0 {
            format!(
                "Auto Draft (face {:.0}%): Exp {:+.2}, WB {:+.0}/{:+.0}, C {:+.0}, H {:+.0}, S {:+.0}{}",
                primary_face_area * 100.0,
                exposure,
                temperature,
                tint,
                contrast,
                highlights,
                shadows,
                if is_unsure { " [review]" } else { "" }
            )
        } else {
            format!(
                "Auto Draft: Exp {:+.2}, WB {:+.0}/{:+.0}, C {:+.0}, H {:+.0}, S {:+.0}{}",
                exposure,
                temperature,
                tint,
                contrast,
                highlights,
                shadows,
                if is_unsure { " [review]" } else { "" }
            )
        };

        AutoDraftResult {
            settings: EditSettings {
                exposure,
                contrast,
                highlights,
                shadows,
                whites,
                blacks,
                temperature,
                tint,
                saturation,
                ..base
            },
            is_unsure,
            primary_face_area_fraction: primary_face_area,
            summary,
        }
    }

    /// Apply geometry transforms (90° turns, flips, straighten, and optional crop).
    pub fn apply_geometry(&self, settings: &EditSettings, apply_crop: bool) -> std::borrow::Cow<'_, Self> {
        let mut owned: Option<Self> = None;
        if settings.rotation_quarter_turns % 4 != 0 {
            owned = Some(self.rotated_quarter_turns(settings.rotation_quarter_turns));
        }
        if settings.flip_horizontal || settings.flip_vertical {
            let src = owned.as_ref().unwrap_or(self);
            owned = Some(src.flipped(settings.flip_horizontal, settings.flip_vertical));
        }
        if settings.straighten_degrees.abs() >= 0.01 {
            let src = owned.as_ref().unwrap_or(self);
            owned = Some(src.straightened(settings.straighten_degrees));
        }
        if apply_crop && !settings.crop.is_full() {
            let src = owned.as_ref().unwrap_or(self);
            owned = Some(src.cropped(settings.crop));
        }
        match owned {
            Some(img) => std::borrow::Cow::Owned(img),
            None => std::borrow::Cow::Borrowed(self),
        }
    }

    /// Render the linear image with `EditSettings` (including rotation + crop + layers + redactions) into `(width, height, bgra8)`.
    pub fn render_bgra8_rotated(&self, settings: &EditSettings) -> (u32, u32, Vec<u8>) {
        self.render_bgra8_rotated_with_overlay(settings, None)
    }

    /// Same as `render_bgra8_rotated`, plus an optional ruby-lith mask overlay for the given layer id (for interactive editing only).
    pub fn render_bgra8_rotated_with_overlay(
        &self,
        settings: &EditSettings,
        overlay_layer_id: Option<crate::layer_id::LayerId>,
    ) -> (u32, u32, Vec<u8>) {
        self.render_bgra8_full_options(settings, overlay_layer_id, false, true)
    }

    /// Compute the unclamped float32 edited linear buffer (global + linear mask layers + vignette +
    /// HDR-safe curves + HDR peak roll-off), without allocating or encoding a BGRA8 display buffer.
    /// Used directly by 16-bit archival exports and shared with `render_with_linear_output`.
    pub fn render_linear_only(&self, settings: &EditSettings, apply_crop: bool) -> LinearImage {
        let (width, height, _, _, lin_buf) = self.render_linear_pipeline(settings, apply_crop);
        LinearImage::new(width, height, lin_buf)
    }

    fn render_linear_pipeline(
        &self,
        settings: &EditSettings,
        apply_crop: bool,
    ) -> (u32, u32, PrecomputedParams, Vec<MaskLayer>, Vec<f32>) {
        let src_img = self.apply_geometry(settings, apply_crop);
        src_img.render_linear_pipeline_geometry_applied(settings, apply_crop)
    }

    /// `render_linear_pipeline` on an image that already has `settings`' rotation/flip/straighten
    /// (and, when `apply_crop`, crop) applied. `settings` is still needed to project mask layers.
    fn render_linear_pipeline_geometry_applied(
        &self,
        settings: &EditSettings,
        apply_crop: bool,
    ) -> (u32, u32, PrecomputedParams, Vec<MaskLayer>, Vec<f32>) {
        let src_img = self;
        let w = src_img.width as usize;
        let h = src_img.height as usize;
        let params = PrecomputedParams::from_settings(settings);
        let mut lin_buf = vec![0.0f32; w * h * 3];

        // 1. Global linear tonal & color pass (unclipped above 1.0!)
        lin_buf
            .par_chunks_mut(4096 * 3)
            .zip(src_img.pixels.par_chunks(4096 * 3))
            .for_each(|(dst_chunk, src_chunk)| {
                for (dst, src) in dst_chunk.chunks_exact_mut(3).zip(src_chunk.chunks_exact(3)) {
                    let (r, g, b) = process_pixel_unclipped(src[0], src[1], src[2], &params);
                    dst[0] = r;
                    dst[1] = g;
                    dst[2] = b;
                }
            });

        // 2. Local mask tonal passes in full float32 linear space (preserves full HDR & RAW headroom!)
        let projected_layers = project_layers_for_crop(settings, apply_crop);

        for layer in &projected_layers {
            if !layer.enabled || !layer.has_tonal_adjustments() {
                continue;
            }
            let mask =
                layer.rasterize_mask_with_context(&projected_layers, w, h, Some(&lin_buf), None);
            let local_settings = layer.to_edit_settings();
            let lparams = PrecomputedParams::from_settings(&local_settings);
            lin_buf
                .par_chunks_mut(w * 3)
                .zip(mask.par_chunks(w))
                .for_each(|(row_lin, row_mask)| {
                    for x in 0..w {
                        let a = row_mask[x];
                        if a <= 0.002 {
                            continue;
                        }
                        let o = x * 3;
                        let (lr, lg, lb) = (row_lin[o], row_lin[o + 1], row_lin[o + 2]);
                        let (nr, ng, nb) = process_pixel_unclipped(lr, lg, lb, &lparams);
                        let inv = 1.0 - a;
                        row_lin[o] = lr * inv + nr * a;
                        row_lin[o + 1] = lg * inv + ng * a;
                        row_lin[o + 2] = lb * inv + nb * a;
                    }
                });
        }

        // 3. Apply linear vignette + HDR-extended tone curves directly in linear float32 space
        //    using precomputed 1D LUTs (zero per-pixel spline solves or powf!).
        let has_vignette = settings.vignette_amount.abs() > 0.25;
        let has_any_curve =
            params.has_rgb_curve || params.has_r_curve || params.has_g_curve || params.has_b_curve;
        let hdr_peak = settings.hdr_peak_linear();
        let hdr_mode = settings.hdr_enabled;

        if has_vignette || has_any_curve || hdr_mode {
            let vig_amt = settings.vignette_amount / 100.0;
            let vig_mid = (settings.vignette_midpoint / 100.0).clamp(0.05, 0.98);
            let vig_feather = (settings.vignette_feather / 100.0).clamp(0.05, 1.0);
            let inv_w = if w > 1 { 1.0 / (w as f32 - 1.0) } else { 0.0 };
            let inv_h = if h > 1 { 1.0 / (h as f32 - 1.0) } else { 0.0 };

            let rgb_lut = linear_curve_luts(settings, &params);

            lin_buf
                .par_chunks_mut(w * 3)
                .enumerate()
                .for_each(|(y, row)| {
                    let ny = y as f32 * inv_h * 2.0 - 1.0;
                    let ny2 = ny * ny;
                    for x in 0..w {
                        let o = x * 3;
                        let (mut r, mut g, mut b) = (row[o], row[o + 1], row[o + 2]);
                        if has_vignette {
                            let nx = x as f32 * inv_w * 2.0 - 1.0;
                            let dist = (nx * nx + ny2).sqrt() / std::f32::consts::SQRT_2;
                            let vm = eval_vignette(dist, vig_amt, vig_mid, vig_feather);
                            r *= vm;
                            g *= vm;
                            b *= vm;
                        }
                        if let Some((ref rl, ref gl, ref bl)) = rgb_lut {
                            r = rl.eval(r);
                            g = gl.eval(g);
                            b = bl.eval(b);
                        }
                        if hdr_mode {
                            // Soft roll-off ONLY near the user's HDR peak headroom (never at 1.0!)
                            let knee = hdr_peak * 0.90;
                            if r > knee {
                                r = soft_clip_at(r, knee, hdr_peak);
                            }
                            if g > knee {
                                g = soft_clip_at(g, knee, hdr_peak);
                            }
                            if b > knee {
                                b = soft_clip_at(b, knee, hdr_peak);
                            }
                        }
                        row[o] = r.max(0.0);
                        row[o + 1] = g.max(0.0);
                        row[o + 2] = b.max(0.0);
                    }
                });
        }

        (src_img.width, src_img.height, params, projected_layers, lin_buf)
    }

    /// Full-control render supporting optional ruby-lith mask overlay, highlight/shadow clipping indicators,
    /// toggling crop application, and optional HDR headroom false-color visualization — returning BOTH the
    /// display BGRA8 and the unclamped float32 edited `LinearImage` (for true HDR scopes & telemetry).
    pub fn render_with_linear_output(
        &self,
        settings: &EditSettings,
        overlay_layer_id: Option<crate::layer_id::LayerId>,
        show_clipping: bool,
        apply_crop: bool,
        hdr_visualize_headroom: bool,
    ) -> (u32, u32, Vec<u8>, LinearImage) {
        self.render_with_linear_output_styled(
            settings,
            overlay_layer_id.map(|id| (id, MaskOverlayStyle::RubyRed)),
            show_clipping,
            apply_crop,
            hdr_visualize_headroom,
        )
    }

    /// Styled variant of `render_with_linear_output` supporting Ruby / Green / White / Matte overlays.
    pub fn render_with_linear_output_styled(
        &self,
        settings: &EditSettings,
        overlay: Option<(crate::layer_id::LayerId, MaskOverlayStyle)>,
        show_clipping: bool,
        apply_crop: bool,
        hdr_visualize_headroom: bool,
    ) -> (u32, u32, Vec<u8>, LinearImage) {
        let src_img = self.apply_geometry(settings, apply_crop);
        src_img.render_with_linear_output_geometry_applied(
            settings,
            overlay,
            show_clipping,
            apply_crop,
            hdr_visualize_headroom,
            LinearOutputNeed::Full,
        )
    }

    /// `render_with_linear_output_styled` on an image that already has `settings`' geometry
    /// applied (see `apply_geometry`), so interactive previews can cache the rotated/cropped
    /// source between frames. Runs the global develop, linear vignette/curves/HDR roll-off and
    /// display encode on the GPU when no local tonal mask layer needs the CPU linear pass.
    pub fn render_with_linear_output_geometry_applied(
        &self,
        settings: &EditSettings,
        overlay: Option<(crate::layer_id::LayerId, MaskOverlayStyle)>,
        show_clipping: bool,
        apply_crop: bool,
        hdr_visualize_headroom: bool,
        linear_need: LinearOutputNeed,
    ) -> (u32, u32, Vec<u8>, LinearImage) {
        let (out_w, out_h) = (self.width, self.height);
        let w = out_w as usize;
        let h = out_h as usize;
        if w == 0 || h == 0 {
            return (out_w, out_h, Vec::new(), LinearImage::new(out_w, out_h, Vec::new()));
        }
        let hdr_peak = settings.hdr_peak_linear();
        let hdr_mode = settings.hdr_enabled;
        let params = PrecomputedParams::from_settings(settings);
        let projected_layers = project_layers_for_crop(settings, apply_crop);
        let has_tonal_layer = projected_layers
            .iter()
            .any(|l| l.enabled && l.has_tonal_adjustments());
        let has_anon_layer = projected_layers.iter().any(MaskLayer::is_active_anonymizer);
        let global_anon = settings.anonymizer.as_ref().is_some_and(|a| a.renders());
        // Steps below that read or rewrite the edited linear buffer need every pixel.
        let full_linear = linear_need == LinearOutputNeed::Full
            || !settings.redactions.is_empty()
            || global_anon
            || has_anon_layer
            || (show_clipping && hdr_mode);

        // 1-4. Global develop + linear vignette/curves/HDR roll-off + display encode.
        let gpu = if has_tonal_layer {
            None
        } else {
            let luts = linear_curve_luts(settings, &params).map(|l| pack_linear_curve_luts_for_gpu(&l));
            let out = match linear_need {
                LinearOutputNeed::ScopeProxy(edge) if !full_linear => {
                    crate::gpu_edits::GpuLinearOutput::Decimated(edge)
                }
                _ => crate::gpu_edits::GpuLinearOutput::Full,
            };
            crate::gpu_edits::render_linear_display_gpu(
                self,
                settings,
                &params,
                luts.as_deref(),
                hdr_visualize_headroom,
                out,
            )
        };
        let (mut bgra, mut lin_img) = match gpu {
            Some(r) => (r.bgra, r.linear),
            None => {
                let (_, _, _, _, lin_buf) =
                    self.render_linear_pipeline_geometry_applied(settings, apply_crop);
                // 4. Encode display BGRA8 (HDR false-color headroom, HDR tone-mapped SDR preview, or SDR)
                let bgra = encode_linear_to_display_bgra(
                    &lin_buf,
                    w,
                    h,
                    settings,
                    &params,
                    hdr_visualize_headroom,
                );
                (bgra, LinearImage::new(out_w, out_h, lin_buf))
            }
        };

        // 5. Post sRGB detail (clarity/sharpness) & film effects (skipped during false-color inspect)
        if !(hdr_mode && hdr_visualize_headroom) {
            apply_post_srgb_effects_bgra(&mut bgra, w, h, settings);
        }

        // 6. Local detail (clarity/sharpness), anonymizer & mask overlays
        apply_mask_anon_and_overlay_bgra(&mut bgra, w, h, &projected_layers, overlay);
        apply_global_anonymizer_bgra(&mut bgra, w, h, settings);

        let projected_redactions: Vec<RedactRegion> = if !settings.redactions.is_empty() {
            if apply_crop && !settings.crop.is_full() {
                settings
                    .redactions
                    .iter()
                    .filter_map(|r| r.project_into_crop(settings.crop))
                    .collect()
            } else {
                settings.redactions.clone()
            }
        } else {
            Vec::new()
        };

        if !projected_redactions.is_empty() {
            apply_redactions_bgra(&mut bgra, w, h, &projected_redactions);
        }

        // Mirror privacy redactions & active Anonymizer masks into the edited linear buffer so macOS EDR/HDR
        // direct Metal presentation never exposes unredacted subjects over the BGRA canvas.
        if !projected_redactions.is_empty() {
            let use_bgra = !(hdr_mode && hdr_visualize_headroom);
            for raw_region in &projected_redactions {
                let reg = raw_region.sanitized();
                let x0 = ((reg.x * w as f32).floor() as usize).min(w - 1);
                let y0 = ((reg.y * h as f32).floor() as usize).min(h - 1);
                let x1 = (((reg.x + reg.w) * w as f32).ceil() as usize)
                    .max(x0 + 1)
                    .min(w);
                let y1 = (((reg.y + reg.h) * h as f32).ceil() as usize)
                    .max(y0 + 1)
                    .min(h);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let lo = (y * w + x) * 3;
                        if use_bgra {
                            let bo = (y * w + x) * 4;
                            lin_img.pixels[lo] = srgb_to_linear(bgra[bo + 2] as f32 / 255.0);
                            lin_img.pixels[lo + 1] = srgb_to_linear(bgra[bo + 1] as f32 / 255.0);
                            lin_img.pixels[lo + 2] = srgb_to_linear(bgra[bo] as f32 / 255.0);
                        } else {
                            lin_img.pixels[lo] = 0.0;
                            lin_img.pixels[lo + 1] = 0.0;
                            lin_img.pixels[lo + 2] = 0.0;
                        }
                    }
                }
            }
        }
        if global_anon {
            let use_bgra = !(hdr_mode && hdr_visualize_headroom);
            for idx in 0..(w * h) {
                let lo = idx * 3;
                let bo = idx * 4;
                for (k, ch) in [2usize, 1, 0].iter().enumerate() {
                    lin_img.pixels[lo + k] = if use_bgra {
                        srgb_to_linear(bgra[bo + ch] as f32 / 255.0)
                    } else {
                        0.0
                    };
                }
            }
        }
        if has_anon_layer {
            let use_bgra = !(hdr_mode && hdr_visualize_headroom);
            for layer in &projected_layers {
                if !layer.is_active_anonymizer() {
                    continue;
                }
                let alpha =
                    layer.rasterize_mask_with_context(&projected_layers, w, h, Some(&lin_img.pixels[..]), None);
                for idx in 0..(w * h) {
                    let a = alpha[idx];
                    if a <= 0.004 {
                        continue;
                    }
                    let lo = idx * 3;
                    let (tr, tg, tb) = if use_bgra {
                        let bo = idx * 4;
                        (
                            srgb_to_linear(bgra[bo + 2] as f32 / 255.0),
                            srgb_to_linear(bgra[bo + 1] as f32 / 255.0),
                            srgb_to_linear(bgra[bo] as f32 / 255.0),
                        )
                    } else {
                        (0.0, 0.0, 0.0)
                    };
                    let inv = 1.0 - a;
                    lin_img.pixels[lo] = lin_img.pixels[lo] * inv + tr * a;
                    lin_img.pixels[lo + 1] = lin_img.pixels[lo + 1] * inv + tg * a;
                    lin_img.pixels[lo + 2] = lin_img.pixels[lo + 2] * inv + tb * a;
                }
            }
        }

        if !(hdr_mode && hdr_visualize_headroom) && !settings.watermarks.is_empty() {
            let crop = (apply_crop && !settings.crop.is_full()).then_some(settings.crop);
            apply_watermark_layers_bgra(&mut bgra, w, h, &settings.watermarks, crop);
        }

        if show_clipping {
            if hdr_mode {
                apply_hdr_clipping_overlay_bgra(&mut bgra, &lin_img.pixels, hdr_peak);
            } else {
                apply_clipping_overlay_bgra(&mut bgra);
            }
        }

        let linear = match linear_need {
            LinearOutputNeed::ScopeProxy(edge)
                if out_w.max(out_h) > edge && lin_img.width == out_w && lin_img.height == out_h =>
            {
                decimate_linear(&lin_img.pixels, out_w, out_h, edge)
            }
            _ => lin_img,
        };
        (out_w, out_h, bgra, linear)
    }

    /// Full-control render supporting optional ruby-lith mask overlay, highlight/shadow clipping indicators,
    /// and toggling crop application (e.g., showing full uncropped frame during interactive crop drag).
    pub fn render_bgra8_full_options(
        &self,
        settings: &EditSettings,
        overlay_layer_id: Option<crate::layer_id::LayerId>,
        show_clipping: bool,
        apply_crop: bool,
    ) -> (u32, u32, Vec<u8>) {
        let src_img = self.apply_geometry(settings, apply_crop);
        src_img.render_bgra8_full_options_geometry_applied(
            settings,
            overlay_layer_id,
            show_clipping,
            apply_crop,
        )
    }

    /// `render_bgra8_full_options` on an image that already has `settings`' geometry applied.
    pub fn render_bgra8_full_options_geometry_applied(
        &self,
        settings: &EditSettings,
        overlay_layer_id: Option<crate::layer_id::LayerId>,
        show_clipping: bool,
        apply_crop: bool,
    ) -> (u32, u32, Vec<u8>) {
        if settings.hdr_enabled {
            let (w, h, bgra, _) = self.render_with_linear_output_geometry_applied(
                settings,
                overlay_layer_id.map(|id| (id, MaskOverlayStyle::RubyRed)),
                show_clipping,
                apply_crop,
                false,
                LinearOutputNeed::ScopeProxy(256),
            );
            return (w, h, bgra);
        }
        let src_img = self;
        let has_linear_mask_tonal = settings
            .layers
            .iter()
            .any(|l| l.enabled && l.has_tonal_adjustments());

        let mut bgra = if has_linear_mask_tonal {
            // Run global + local mask tonal passes in full float32 linear space to preserve RAW highlight headroom!
            src_img.render_with_linear_masks_bgra8(settings, apply_crop, overlay_layer_id)
        } else {
            let mut b = src_img.render_base_bgra8_only(settings);
            apply_post_layers_bgra_with_crop(
                &mut b,
                src_img.width,
                src_img.height,
                settings,
                overlay_layer_id.map(|id| (id, MaskOverlayStyle::RubyRed)),
                apply_crop,
            );
            b
        };

        if show_clipping {
            apply_clipping_overlay_bgra(&mut bgra);
        }
        (src_img.width, src_img.height, bgra)
    }

    /// Render global linear pass -> linear-space MaskLayer tonal passes -> sRGB + curves + detail + film + anonymizer/overlay.
    fn render_with_linear_masks_bgra8(
        &self,
        settings: &EditSettings,
        apply_crop: bool,
        overlay_layer_id: Option<crate::layer_id::LayerId>,
    ) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let params = PrecomputedParams::from_settings(settings);
        let mut lin_buf = vec![0.0f32; w * h * 3];

        // 1. Global linear tonal & color pass (unclipped above 1.0 until final output!)
        lin_buf
            .par_chunks_mut(4096 * 3)
            .zip(self.pixels.par_chunks(4096 * 3))
            .for_each(|(dst_chunk, src_chunk)| {
                for (dst, src) in dst_chunk.chunks_exact_mut(3).zip(src_chunk.chunks_exact(3)) {
                    let (r, g, b) = process_pixel_unclipped(src[0], src[1], src[2], &params);
                    dst[0] = r;
                    dst[1] = g;
                    dst[2] = b;
                }
            });

        // 2. Local mask tonal passes in linear float space (preserves full RAW headroom!)
        let projected_layers: Vec<MaskLayer> = if apply_crop && !settings.crop.is_full() {
            settings
                .layers
                .iter()
                .map(|l| l.project_into_crop(settings.crop))
                .collect()
        } else {
            settings.layers.clone()
        };

        for layer in &projected_layers {
            if !layer.enabled || !layer.has_tonal_adjustments() {
                continue;
            }
            let mask =
                layer.rasterize_mask_with_context(&projected_layers, w, h, Some(&lin_buf), None);
            let local_settings = layer.to_edit_settings();
            let lparams = PrecomputedParams::from_settings(&local_settings);
            lin_buf
                .par_chunks_mut(w * 3)
                .zip(mask.par_chunks(w))
                .for_each(|(row_lin, row_mask)| {
                    for x in 0..w {
                        let a = row_mask[x];
                        if a <= 0.002 {
                            continue;
                        }
                        let o = x * 3;
                        let (lr, lg, lb) = (row_lin[o], row_lin[o + 1], row_lin[o + 2]);
                        let (nr, ng, nb) = process_pixel_unclipped(lr, lg, lb, &lparams);
                        let inv = 1.0 - a;
                        row_lin[o] = lr * inv + nr * a;
                        row_lin[o + 1] = lg * inv + ng * a;
                        row_lin[o + 2] = lb * inv + nb * a;
                    }
                });
        }

        // 3. Apply vignette in linear space, soft-clip, encode sRGB + curves
        let mut bgra = finish_linear_to_bgra(&lin_buf, w, h, settings, &params);

        // 4. Local detail (clarity/sharpness) + film effects
        apply_post_srgb_effects_bgra(&mut bgra, w, h, settings);

        // 5. Local detail, anonymizer & mask overlays (skip linear tonal since already applied)
        apply_mask_anon_and_overlay_bgra(
            &mut bgra,
            w,
            h,
            &projected_layers,
            overlay_layer_id.map(|id| (id, MaskOverlayStyle::RubyRed)),
        );
        apply_global_anonymizer_bgra(&mut bgra, w, h, settings);

        if !settings.redactions.is_empty() {
            if apply_crop && !settings.crop.is_full() {
                let projected: Vec<RedactRegion> = settings
                    .redactions
                    .iter()
                    .filter_map(|r| r.project_into_crop(settings.crop))
                    .collect();
                apply_redactions_bgra(&mut bgra, w, h, &projected);
            } else {
                apply_redactions_bgra(&mut bgra, w, h, &settings.redactions);
            }
        }
        if !settings.watermarks.is_empty() {
            let crop = (apply_crop && !settings.crop.is_full()).then_some(settings.crop);
            apply_watermark_layers_bgra(&mut bgra, w, h, &settings.watermarks, crop);
        }
        bgra
    }

    pub fn render_bgra8(&self, settings: &EditSettings) -> Vec<u8> {
        let mut effective = settings.clone();
        effective.rotation_quarter_turns = 0;
        effective.straighten_degrees = 0.0;
        effective.flip_horizontal = false;
        effective.flip_vertical = false;
        effective.crop = CropRect::default();
        self.render_bgra8_full_options(&effective, None, false, false).2
    }

    /// Render only the global base pass (tone, color, HSL, split tone, curve, detail, film)
    /// WITHOUT local mask layers or redactions, so interactive brush/layer edits can cache and
    /// reuse it. `self` must already have `settings`' geometry applied with the crop.
    pub fn render_base_bgra8_geometry_applied(&self, settings: &EditSettings) -> Vec<u8> {
        self.render_base_bgra8_only(settings)
    }

    fn render_base_bgra8_only(&self, settings: &EditSettings) -> Vec<u8> {
        let params = PrecomputedParams::from_settings(settings);
        let w = self.width as usize;
        let h = self.height as usize;

        let mut bgra = crate::gpu_edits::render_base_bgra8_gpu(self, settings, &params)
            .unwrap_or_else(|| self.render_base_bgra8_cpu(settings, &params));

        apply_post_srgb_effects_bgra(&mut bgra, w, h, settings);

        bgra
    }

    pub(crate) fn render_base_bgra8_cpu(
        &self,
        settings: &EditSettings,
        params: &PrecomputedParams,
    ) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let pixel_count = w * h;
        let mut bgra = vec![0u8; pixel_count * 4];
        let has_vignette = settings.vignette_amount.abs() > 0.25;
        let vig_amt = settings.vignette_amount / 100.0;
        let vig_mid = (settings.vignette_midpoint / 100.0).clamp(0.05, 0.98);
        let vig_feather = (settings.vignette_feather / 100.0).clamp(0.05, 1.0);
        let inv_w = if w > 1 { 1.0 / (w as f32 - 1.0) } else { 0.0 };
        let inv_h = if h > 1 { 1.0 / (h as f32 - 1.0) } else { 0.0 };

        bgra.par_chunks_mut(w * 4)
            .zip(self.pixels.par_chunks(w * 3))
            .enumerate()
            .for_each(|(y, (dst_row, src_row))| {
                let ny = y as f32 * inv_h * 2.0 - 1.0;
                let ny2 = ny * ny;
                for x in 0..w {
                    let s = x * 3;
                    let d = x * 4;
                    let (mut r, mut g, mut b) =
                        process_pixel(src_row[s], src_row[s + 1], src_row[s + 2], params);
                    if has_vignette {
                        let nx = x as f32 * inv_w * 2.0 - 1.0;
                        let dist = (nx * nx + ny2).sqrt() / std::f32::consts::SQRT_2;
                        let vm = eval_vignette(dist, vig_amt, vig_mid, vig_feather);
                        r = (r * vm).clamp(0.0, 1.0);
                        g = (g * vm).clamp(0.0, 1.0);
                        b = (b * vm).clamp(0.0, 1.0);
                    }
                    let mut sr = linear_to_srgb_u8(r);
                    let mut sg = linear_to_srgb_u8(g);
                    let mut sb = linear_to_srgb_u8(b);
                    if params.has_rgb_curve {
                        sr = params.curve_lut[sr as usize];
                        sg = params.curve_lut[sg as usize];
                        sb = params.curve_lut[sb as usize];
                    }
                    if params.has_r_curve {
                        sr = params.curve_r_lut[sr as usize];
                    }
                    if params.has_g_curve {
                        sg = params.curve_g_lut[sg as usize];
                    }
                    if params.has_b_curve {
                        sb = params.curve_b_lut[sb as usize];
                    }
                    dst_row[d] = sb;
                    dst_row[d + 1] = sg;
                    dst_row[d + 2] = sr;
                    dst_row[d + 3] = 255;
                }
            });

        bgra
    }

    pub fn render_rgb8_rotated(&self, settings: &EditSettings) -> (u32, u32, Vec<u8>) {
        let (w, h, bgra) = self.render_bgra8_rotated(settings);
        let rgb = bgra_to_rgb_par(&bgra);
        (w, h, rgb)
    }

    pub fn render_rgb8(&self, settings: &EditSettings) -> Vec<u8> {
        let bgra = self.render_bgra8(settings);
        bgra_to_rgb_par(&bgra)
    }
}

fn bgra_to_rgb_par(bgra: &[u8]) -> Vec<u8> {
    let pixel_count = bgra.len() / 4;
    let mut rgb = vec![0u8; pixel_count * 3];
    rgb.par_chunks_mut(4096 * 3)
        .zip(bgra.par_chunks(4096 * 4))
        .for_each(|(dst_chunk, src_chunk)| {
            for (dst, src) in dst_chunk.chunks_exact_mut(3).zip(src_chunk.chunks_exact(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
            }
        });
    rgb
}

fn finish_linear_to_bgra(
    lin_buf: &[f32],
    w: usize,
    h: usize,
    settings: &EditSettings,
    params: &PrecomputedParams,
) -> Vec<u8> {
    let mut bgra = vec![0u8; w * h * 4];
    let has_vignette = settings.vignette_amount.abs() > 0.25;
    let vig_amt = settings.vignette_amount / 100.0;
    let vig_mid = (settings.vignette_midpoint / 100.0).clamp(0.05, 0.98);
    let vig_feather = (settings.vignette_feather / 100.0).clamp(0.05, 1.0);
    let inv_w = if w > 1 { 1.0 / (w as f32 - 1.0) } else { 0.0 };
    let inv_h = if h > 1 { 1.0 / (h as f32 - 1.0) } else { 0.0 };

    bgra.par_chunks_mut(w * 4)
        .zip(lin_buf.par_chunks(w * 3))
        .enumerate()
        .for_each(|(y, (dst_row, src_row))| {
            let ny = y as f32 * inv_h * 2.0 - 1.0;
            let ny2 = ny * ny;
            for x in 0..w {
                let s = x * 3;
                let d = x * 4;
                let (mut r, mut g, mut b) = (src_row[s], src_row[s + 1], src_row[s + 2]);
                if params.tone_mapping == ToneMappingMode::AgX {
                    let (ar, ag, ab) = agx_tonemap_linear(r, g, b);
                    r = ar;
                    g = ag;
                    b = ab;
                } else if r > 0.96 || g > 0.96 || b > 0.96 {
                    r = soft_clip(r);
                    g = soft_clip(g);
                    b = soft_clip(b);
                }
                if has_vignette {
                    let nx = x as f32 * inv_w * 2.0 - 1.0;
                    let dist = (nx * nx + ny2).sqrt() / std::f32::consts::SQRT_2;
                    let vm = eval_vignette(dist, vig_amt, vig_mid, vig_feather);
                    r *= vm;
                    g *= vm;
                    b *= vm;
                }
                let mut sr = linear_to_srgb_u8(r.clamp(0.0, 1.0));
                let mut sg = linear_to_srgb_u8(g.clamp(0.0, 1.0));
                let mut sb = linear_to_srgb_u8(b.clamp(0.0, 1.0));
                if params.has_rgb_curve {
                    sr = params.curve_lut[sr as usize];
                    sg = params.curve_lut[sg as usize];
                    sb = params.curve_lut[sb as usize];
                }
                if params.has_r_curve {
                    sr = params.curve_r_lut[sr as usize];
                }
                if params.has_g_curve {
                    sg = params.curve_g_lut[sg as usize];
                }
                if params.has_b_curve {
                    sb = params.curve_b_lut[sb as usize];
                }
                dst_row[d] = sb;
                dst_row[d + 1] = sg;
                dst_row[d + 2] = sr;
                dst_row[d + 3] = 255;
            }
        });
    bgra
}

#[inline(always)]
fn eval_vignette(dist: f32, amount: f32, midpoint: f32, feather: f32) -> f32 {
    let start = (midpoint - feather * 0.55).clamp(0.0, 0.95);
    let end = (midpoint + feather * 0.65).clamp(start + 0.05, 1.4);
    let t = ((dist - start) / (end - start)).clamp(0.0, 1.0);
    let smooth = t * t * (3.0 - 2.0 * t);
    // Smooth exponential EV falloff (PR #152) avoiding harsh linear edge clipping
    if amount < 0.0 {
        2.0f32.powf(amount * 2.4 * smooth).max(0.02)
    } else {
        2.0f32.powf(amount * 1.4 * smooth)
    }
}

/// Apply classic Chroma/Luma NR, multi-scale Clarity, 3×3 Sharpness, Halation, Bloom, and Film Grain on sRGB BGRA8.
fn apply_post_srgb_effects_bgra(bgra: &mut [u8], w: usize, h: usize, settings: &EditSettings) {
    if settings.chroma_noise_reduction > 0.5 {
        apply_chroma_noise_reduction_bgra(bgra, w, h, settings.chroma_noise_reduction);
    }
    if settings.luma_noise_reduction > 0.5 {
        apply_luma_noise_reduction_bgra(bgra, w, h, settings.luma_noise_reduction);
    }
    if settings.clarity.abs() > 0.5 {
        apply_multiscale_clarity_bgra(bgra, w, h, settings.clarity);
    }
    if settings.sharpness > 0.5 {
        apply_sharpness_pass_bgra(bgra, w, h, settings.sharpness);
    }
    if settings.halation > 0.5 || settings.bloom > 0.5 {
        apply_halation_bloom_bgra(bgra, w, h, settings.halation, settings.bloom);
    }
    if settings.edge_blur > 0.5 {
        apply_edge_blur_bgra(bgra, w, h, settings.edge_blur);
    }
    if settings.grain_amount > 0.5 {
        apply_film_grain_bgra(bgra, w, h, settings.grain_amount, settings.grain_size);
    }
}

/// Built-in 1-click Film Emulation stock looks (pure editable Develop parameters, zero gen-AI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilmLookPreset {
    Neutral,
    ClassicChrome,
    PortraWarm,
    Cinestill800T,
    TriX400,
    Kodachrome,
}

impl FilmLookPreset {
    pub const ALL: [Self; 6] = [
        Self::Neutral,
        Self::ClassicChrome,
        Self::PortraWarm,
        Self::Cinestill800T,
        Self::TriX400,
        Self::Kodachrome,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Neutral => tr!("Neutral"),
            Self::ClassicChrome => "Classic Chrome",
            Self::PortraWarm => "Portra 400",
            Self::Cinestill800T => "CineStill 800T",
            Self::TriX400 => "Tri-X 400 B&W",
            Self::Kodachrome => "Kodachrome",
        }
    }

    pub fn apply(self, s: &mut EditSettings) {
        // Reset film-specific look fields cleanly before stamping the chosen stock
        s.black_and_white = false;
        s.tone_mapping = ToneMappingMode::Standard;
        s.split_shadow_sat = 0.0;
        s.split_highlight_sat = 0.0;
        s.split_balance = 0.0;
        s.grain_amount = 0.0;
        s.grain_size = 25.0;
        s.halation = 0.0;
        s.bloom = 0.0;
        s.edge_blur = 0.0;
        s.vignette_amount = 0.0;
        match self {
            Self::Neutral => {
                s.contrast = 0.0;
                s.saturation = 0.0;
                s.density = 0.0;
            }
            Self::ClassicChrome => {
                s.tone_mapping = ToneMappingMode::AgX;
                s.contrast = 16.0;
                s.saturation = -14.0;
                s.density = 18.0;
                s.split_shadow_hue = 205.0;
                s.split_shadow_sat = 14.0;
                s.split_highlight_hue = 42.0;
                s.split_highlight_sat = 10.0;
                s.grain_amount = 16.0;
                s.grain_size = 24.0;
                s.vignette_amount = -12.0;
            }
            Self::PortraWarm => {
                s.tone_mapping = ToneMappingMode::AgX;
                s.contrast = 6.0;
                s.saturation = 6.0;
                s.vibrance = 10.0;
                s.split_shadow_hue = 38.0;
                s.split_shadow_sat = 12.0;
                s.split_highlight_hue = 48.0;
                s.split_highlight_sat = 16.0;
                s.grain_amount = 18.0;
                s.grain_size = 28.0;
                s.bloom = 12.0;
            }
            Self::Cinestill800T => {
                s.tone_mapping = ToneMappingMode::AgX;
                s.contrast = 18.0;
                s.split_shadow_hue = 195.0;
                s.split_shadow_sat = 26.0;
                s.split_highlight_hue = 28.0;
                s.split_highlight_sat = 18.0;
                s.halation = 48.0;
                s.bloom = 18.0;
                s.grain_amount = 28.0;
                s.grain_size = 34.0;
                s.vignette_amount = -18.0;
            }
            Self::TriX400 => {
                s.black_and_white = true;
                s.tone_mapping = ToneMappingMode::AgX;
                s.contrast = 28.0;
                s.blacks = -10.0;
                s.grain_amount = 34.0;
                s.grain_size = 36.0;
                s.vignette_amount = -16.0;
            }
            Self::Kodachrome => {
                s.tone_mapping = ToneMappingMode::AgX;
                s.contrast = 22.0;
                s.saturation = 14.0;
                s.density = 22.0;
                s.split_shadow_hue = 215.0;
                s.split_shadow_sat = 12.0;
                s.split_highlight_hue = 36.0;
                s.split_highlight_sat = 18.0;
                s.grain_amount = 14.0;
                s.grain_size = 22.0;
                s.vignette_amount = -14.0;
                s.edge_blur = 10.0;
            }
        }
    }
}

/// Radial optical lens-edge softness blur (`0..=100`): keeps the center 40% sharp and smoothly
/// blends in multi-pass blurred pixels toward the corners.
fn apply_edge_blur_bgra(bgra: &mut [u8], w: usize, h: usize, amount: f32) {
    if w < 8 || h < 8 || amount <= 0.5 {
        return;
    }
    let s = (amount / 100.0).clamp(0.0, 1.0);
    let mut blurred = bgra.to_vec();
    let radius = ((w.min(h) as f32 * (0.004 + s * 0.016)).round() as usize).clamp(2, 28);
    fast_box_blur_bgra(&mut blurred, w, h, radius, 2);

    let inv_w = if w > 1 { 1.0 / (w as f32 - 1.0) } else { 0.0 };
    let inv_h = if h > 1 { 1.0 / (h as f32 - 1.0) } else { 0.0 };
    let stride = w * 4;
    bgra.par_chunks_mut(stride)
        .zip(blurred.par_chunks(stride))
        .enumerate()
        .for_each(|(y, (dst_row, blur_row))| {
            let ny = y as f32 * inv_h * 2.0 - 1.0;
            let ny2 = ny * ny;
            for x in 0..w {
                let nx = x as f32 * inv_w * 2.0 - 1.0;
                let dist = (nx * nx + ny2).sqrt() / std::f32::consts::SQRT_2;
                let t = ((dist - 0.35) / 0.65).clamp(0.0, 1.0);
                let alpha = (t * t * (3.0 - 2.0 * t) * s).clamp(0.0, 1.0);
                if alpha <= 0.003 {
                    continue;
                }
                let inv = 1.0 - alpha;
                let o = x * 4;
                dst_row[o] = (dst_row[o] as f32 * inv + blur_row[o] as f32 * alpha).round() as u8;
                dst_row[o + 1] =
                    (dst_row[o + 1] as f32 * inv + blur_row[o + 1] as f32 * alpha).round() as u8;
                dst_row[o + 2] =
                    (dst_row[o + 2] as f32 * inv + blur_row[o + 2] as f32 * alpha).round() as u8;
            }
        });
}

/// Classic Chroma Noise Reduction: converts BGRA -> BT.709 YCbCr, runs a multi-pass separable
/// blur exclusively on Cb/Cr chroma planes (leaving Y luminance sharpness 100% intact), then
/// converts back to BGRA.
fn apply_chroma_noise_reduction_bgra(bgra: &mut [u8], w: usize, h: usize, strength: f32) {
    if w < 3 || h < 3 || strength <= 0.5 {
        return;
    }
    let s = (strength / 100.0).clamp(0.0, 1.0);
    let n = w * h;
    let mut y_plane = vec![0.0f32; n];
    let mut cb_plane = vec![0.0f32; n];
    let mut cr_plane = vec![0.0f32; n];

    y_plane
        .par_chunks_mut(w)
        .zip(cb_plane.par_chunks_mut(w))
        .zip(cr_plane.par_chunks_mut(w))
        .zip(bgra.par_chunks(w * 4))
        .for_each(|(((yr, cbr), crr), src)| {
            for x in 0..w {
                let o = x * 4;
                let b = src[o] as f32;
                let g = src[o + 1] as f32;
                let r = src[o + 2] as f32;
                let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                yr[x] = y;
                cbr[x] = (b - y) * 0.5389;
                crr[x] = (r - y) * 0.6350;
            }
        });

    let res_scale = (w.min(h) as f32 / 1200.0).clamp(0.6, 2.5);
    let radius = ((1.5 + s * 6.5) * res_scale).round() as usize;
    let radius = radius.clamp(1, 14);
    let mut cb_blur = cb_plane.clone();
    let mut cr_blur = cr_plane.clone();
    fast_box_blur_f32(&mut cb_blur, w, h, radius, 2);
    fast_box_blur_f32(&mut cr_blur, w, h, radius, 2);

    bgra.par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(row_y, dst)| {
            let row_off = row_y * w;
            for x in 0..w {
                let idx = row_off + x;
                let y = y_plane[idx];
                let cb = cb_plane[idx] * (1.0 - s) + cb_blur[idx] * s;
                let cr = cr_plane[idx] * (1.0 - s) + cr_blur[idx] * s;
                let r = y + cr * 1.5748;
                let g = y - cb * 0.1873 - cr * 0.4681;
                let b = y + cb * 1.8556;
                let o = x * 4;
                dst[o] = b.round().clamp(0.0, 255.0) as u8;
                dst[o + 1] = g.round().clamp(0.0, 255.0) as u8;
                dst[o + 2] = r.round().clamp(0.0, 255.0) as u8;
            }
        });
}

/// Classic Edge-Preserving Luminance Noise Reduction: 5×5 bilateral filter on BT.709 Y luminance
/// that smooths flat shadow/midtone grain while keeping crisp structural edges sharp.
/// Uses a 4 KB range-weight LUT (zero per-pixel `exp()`) and fuses write-back into `bgra` in one pass.
fn apply_luma_noise_reduction_bgra(bgra: &mut [u8], w: usize, h: usize, strength: f32) {
    if w < 5 || h < 5 || strength <= 0.5 {
        return;
    }
    let s = (strength / 100.0).clamp(0.0, 1.0);
    let n = w * h;
    let mut y_plane = vec![0.0f32; n];
    y_plane
        .par_chunks_mut(w)
        .zip(bgra.par_chunks(w * 4))
        .for_each(|(yr, src)| {
            for x in 0..w {
                let o = x * 4;
                yr[x] = 0.2126 * src[o + 2] as f32
                    + 0.7152 * src[o + 1] as f32
                    + 0.0722 * src[o] as f32;
            }
        });

    // Range sigma scales from ~7 to ~32 gray levels so real edges (>40 delta) stay untouched.
    // Precompute a 1025-entry range LUT at 0.25 gray-level spacing (4 KB, L1-resident).
    let sigma_r = 7.0 + s * 25.0;
    let inv_2_sigma_r2 = 1.0 / (2.0 * sigma_r * sigma_r);
    let mut range_lut = [0.0f32; 1025];
    for (i, slot) in range_lut.iter_mut().enumerate() {
        let d = i as f32 * 0.25;
        *slot = (-d * d * inv_2_sigma_r2).exp();
    }

    const SPATIAL: [[f32; 5]; 5] = [
        [0.0625, 0.25, 0.375, 0.25, 0.0625],
        [0.25, 0.6065, 0.7788, 0.6065, 0.25],
        [0.375, 0.7788, 1.0, 0.7788, 0.375],
        [0.25, 0.6065, 0.7788, 0.6065, 0.25],
        [0.0625, 0.25, 0.375, 0.25, 0.0625],
    ];

    bgra.par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(py, dst)| {
            let row_off = py * w;
            let y_interior = py >= 2 && py + 2 < h;
            let row_offsets: [usize; 5] = if y_interior {
                [
                    (py - 2) * w,
                    (py - 1) * w,
                    row_off,
                    (py + 1) * w,
                    (py + 2) * w,
                ]
            } else {
                let h_max = h as isize - 1;
                [
                    (py as isize - 2).clamp(0, h_max) as usize * w,
                    (py as isize - 1).clamp(0, h_max) as usize * w,
                    row_off,
                    (py as isize + 1).clamp(0, h_max) as usize * w,
                    (py as isize + 2).clamp(0, h_max) as usize * w,
                ]
            };

            for px in 0..w {
                let center = y_plane[row_off + px];
                let mut sum = 0.0f32;
                let mut wsum = 0.0f32;

                if px >= 2 && px + 2 < w {
                    let x0 = px - 2;
                    for (ky, spatial_row) in SPATIAL.iter().enumerate() {
                        let r = &y_plane[row_offsets[ky] + x0..row_offsets[ky] + x0 + 5];
                        for kx in 0..5 {
                            let v = r[kx];
                            let idx = ((v - center).abs() * 4.0) as usize;
                            let wt = spatial_row[kx] * range_lut[idx.min(1024)];
                            sum += v * wt;
                            wsum += wt;
                        }
                    }
                } else {
                    let w_max = w as isize - 1;
                    for (ky, spatial_row) in SPATIAL.iter().enumerate() {
                        let ro = row_offsets[ky];
                        for (kx, &sw) in spatial_row.iter().enumerate() {
                            let sx = (px as isize + kx as isize - 2).clamp(0, w_max) as usize;
                            let v = y_plane[ro + sx];
                            let idx = ((v - center).abs() * 4.0) as usize;
                            let wt = sw * range_lut[idx.min(1024)];
                            sum += v * wt;
                            wsum += wt;
                        }
                    }
                }

                let filtered = if wsum > 1e-5 { sum / wsum } else { center };
                let delta = (filtered - center) * s;
                if delta.abs() < 1e-4 {
                    continue;
                }
                let o = px * 4;
                dst[o] = (dst[o] as f32 + delta).round().clamp(0.0, 255.0) as u8;
                dst[o + 1] = (dst[o + 1] as f32 + delta).round().clamp(0.0, 255.0) as u8;
                dst[o + 2] = (dst[o + 2] as f32 + delta).round().clamp(0.0, 255.0) as u8;
            }
        });
}

fn box_blur_horizontal_f32(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let r = radius.min(w.saturating_sub(1));
    dst.par_chunks_mut(w)
        .zip(src.par_chunks(w))
        .for_each(|(d_row, s_row)| {
            let mut sum = 0.0f32;
            let init_end = (r + 1).min(w);
            for &v in &s_row[..init_end] {
                sum += v;
            }
            let mut cnt = init_end as f32;
            for x in 0..w {
                d_row[x] = sum / cnt;
                let add_x = x + r + 1;
                if add_x < w {
                    sum += s_row[add_x];
                    cnt += 1.0;
                }
                if x >= r {
                    sum -= s_row[x - r];
                    cnt -= 1.0;
                }
            }
        });
}

/// Zero-transpose, cache-friendly Rayon horizontal-band vertical sliding-window box blur (`f32`).
fn box_blur_vertical_f32(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let r = radius.min(h.saturating_sub(1));
    let threads = rayon::current_num_threads().max(1);
    let band_h = h.div_ceil(threads * 2).max((2 * r + 1).max(64));

    dst.par_chunks_mut(band_h * w)
        .enumerate()
        .for_each(|(band_idx, band_dst)| {
            let y0 = band_idx * band_h;
            let bh = band_dst.len() / w;
            let mut sums = vec![0.0f32; w];

            let init_lo = y0.saturating_sub(r);
            let init_hi = (y0 + r).min(h - 1);
            for sy in init_lo..=init_hi {
                let s_row = &src[sy * w..(sy + 1) * w];
                for (acc, &v) in sums.iter_mut().zip(s_row.iter()) {
                    *acc += v;
                }
            }
            let mut cnt = (init_hi - init_lo + 1) as f32;

            for by in 0..bh {
                let y = y0 + by;
                let inv_cnt = 1.0 / cnt;
                let d_row = &mut band_dst[by * w..(by + 1) * w];
                for (d, &s) in d_row.iter_mut().zip(sums.iter()) {
                    *d = s * inv_cnt;
                }
                let add_y = y + r + 1;
                if add_y < h {
                    let s_row = &src[add_y * w..(add_y + 1) * w];
                    for (acc, &v) in sums.iter_mut().zip(s_row.iter()) {
                        *acc += v;
                    }
                    cnt += 1.0;
                }
                if y >= r {
                    let rem_y = y - r;
                    let s_row = &src[rem_y * w..(rem_y + 1) * w];
                    for (acc, &v) in sums.iter_mut().zip(s_row.iter()) {
                        *acc -= v;
                    }
                    cnt -= 1.0;
                }
            }
        });
}

fn fast_box_blur_f32(buf: &mut [f32], w: usize, h: usize, radius: usize, passes: usize) {
    if w < 2 || h < 2 || radius == 0 {
        return;
    }
    let mut tmp = vec![0.0f32; w * h];
    for _ in 0..passes {
        box_blur_horizontal_f32(buf, &mut tmp, w, h, radius);
        box_blur_vertical_f32(&tmp, buf, w, h, radius);
    }
}

/// Highlight (>=254) red / shadow (<=1) blue clipping indicator overlay.
fn apply_clipping_overlay_bgra(bgra: &mut [u8]) {
    bgra.par_chunks_mut(4096 * 4).for_each(|chunk| {
        for px in chunk.chunks_exact_mut(4) {
            let (b, g, r) = (px[0], px[1], px[2]);
            if r >= 254 && g >= 254 && b >= 254 {
                px[0] = 45;
                px[1] = 45;
                px[2] = 245;
            } else if r <= 1 && g <= 1 && b <= 1 {
                px[0] = 245;
                px[1] = 110;
                px[2] = 40;
            }
        }
    });
}

/// HDR-aware clipping overlay: flags pixels exceeding `hdr_peak * 0.985` in red and crushed blacks in blue.
fn apply_hdr_clipping_overlay_bgra(bgra: &mut [u8], lin_buf: &[f32], hdr_peak: f32) {
    let hi_thresh = hdr_peak * 0.985;
    bgra.par_chunks_mut(4096 * 4)
        .zip(lin_buf.par_chunks(4096 * 3))
        .for_each(|(dst_chunk, src_chunk)| {
            for (px, lin) in dst_chunk.chunks_exact_mut(4).zip(src_chunk.chunks_exact(3)) {
                let mx = lin[0].max(lin[1]).max(lin[2]);
                if mx >= hi_thresh {
                    px[0] = 45;
                    px[1] = 45;
                    px[2] = 245;
                } else if mx <= 0.0002 {
                    px[0] = 245;
                    px[1] = 110;
                    px[2] = 40;
                }
            }
        });
}

/// Gamut clipping soft-proof overlay: highlights pixels whose linear RGB values fall outside the
/// selected target gamut (`sRGB`, `Display P3`, `Adobe RGB`, or `Rec. 2020`) in magenta and
/// returns the percentage (`0.0..=100.0`) of out-of-gamut pixels.
pub fn apply_gamut_soft_proof_bgra(
    bgra: &mut [u8],
    lin_buf: &[f32],
    target: GamutProofTarget,
) -> f32 {
    if target == GamutProofTarget::Off || bgra.len() < 4 || lin_buf.len() < 3 {
        return 0.0;
    }
    let m: [[f32; 3]; 3] = match target {
        GamutProofTarget::Off => return 0.0,
        GamutProofTarget::Srgb => [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ],
        GamutProofTarget::DisplayP3 => [
            [0.8224620, 0.1775380, 0.0000000],
            [0.0331942, 0.9668058, 0.0000000],
            [0.0170826, 0.0723974, 0.9105200],
        ],
        GamutProofTarget::AdobeRgb => [
            [0.7151687, 0.2848313, 0.0000000],
            [0.0000000, 1.0000000, 0.0000000],
            [0.0000000, 0.0411695, 0.9588305],
        ],
        GamutProofTarget::Rec2020 => [
            [0.6274039, 0.3292830, 0.0433131],
            [0.0690973, 0.9195404, 0.0113623],
            [0.0163914, 0.0880133, 0.8955953],
        ],
    };

    let pixel_count = (bgra.len() / 4).min(lin_buf.len() / 3);
    let oob_count: usize = bgra[..pixel_count * 4]
        .par_chunks_mut(4096 * 4)
        .zip(lin_buf[..pixel_count * 3].par_chunks(4096 * 3))
        .map(|(dst_chunk, src_chunk)| {
            let mut local_oob = 0usize;
            for (px, lin) in dst_chunk.chunks_exact_mut(4).zip(src_chunk.chunks_exact(3)) {
                let (r, g, b) = (lin[0], lin[1], lin[2]);
                let tr = m[0][0] * r + m[0][1] * g + m[0][2] * b;
                let tg = m[1][0] * r + m[1][1] * g + m[1][2] * b;
                let tb = m[2][0] * r + m[2][1] * g + m[2][2] * b;
                let out_low = tr < -0.002 || tg < -0.002 || tb < -0.002;
                let out_high = tr > 1.005 || tg > 1.005 || tb > 1.005;
                if out_low || out_high {
                    local_oob += 1;
                    // Blend crisp magenta warning (BGR: 215, 48, 232) at 75%
                    px[0] = ((px[0] as u32 + 215 * 3) / 4) as u8;
                    px[1] = ((px[1] as u32 + 48 * 3) / 4) as u8;
                    px[2] = ((px[2] as u32 + 232 * 3) / 4) as u8;
                }
            }
            local_oob
        })
        .sum();

    if pixel_count == 0 {
        0.0
    } else {
        (oob_count as f32 / pixel_count as f32) * 100.0
    }
}

/// Precomputed 1D linear-space tone curve LUT (4097 entries over `[0, 1]` + scalar HDR slope
/// above `1.0`), eliminating per-pixel `powf()` and Fritsch-Carlson spline solving.
/// Composed per-channel linear curve LUTs (RGB curve then channel curve), or `None` when no
/// tone curve is active. Shared by the CPU linear pipeline and the GPU linear kernel.
fn linear_curve_luts(
    settings: &EditSettings,
    params: &PrecomputedParams,
) -> Option<(LinearCurveLut, LinearCurveLut, LinearCurveLut)> {
    let has_any_curve =
        params.has_rgb_curve || params.has_r_curve || params.has_g_curve || params.has_b_curve;
    has_any_curve.then(|| {
        let curve = |ch| crate::tone_points::effective(settings, ch);
        let rgb = params.has_rgb_curve.then(|| curve(CurveChannel::Rgb));
        let r_lut = LinearCurveLut::build_composed(
            rgb,
            params.has_r_curve.then(|| curve(CurveChannel::Red)),
        );
        let g_lut = LinearCurveLut::build_composed(
            rgb,
            params.has_g_curve.then(|| curve(CurveChannel::Green)),
        );
        let b_lut = LinearCurveLut::build_composed(
            rgb,
            params.has_b_curve.then(|| curve(CurveChannel::Blue)),
        );
        (r_lut, g_lut, b_lut)
    })
}

/// Pack the linear curve LUTs in the layout `gpu_edits::render_linear_display_gpu` expects.
fn pack_linear_curve_luts_for_gpu(luts: &(LinearCurveLut, LinearCurveLut, LinearCurveLut)) -> Vec<f32> {
    let stride = crate::gpu_edits::LINEAR_LUT_STRIDE;
    let mut out = vec![0.0f32; stride * 3];
    for (ch, lut) in [&luts.0, &luts.1, &luts.2].into_iter().enumerate() {
        let base = ch * stride;
        out[base..base + 4097].copy_from_slice(&lut.table[..]);
        out[base + 4097] = lut.white_end;
    }
    out
}

/// `settings.layers`, projected into crop space when the crop is applied.
fn project_layers_for_crop(settings: &EditSettings, apply_crop: bool) -> Vec<MaskLayer> {
    if apply_crop && !settings.crop.is_full() {
        settings
            .layers
            .iter()
            .map(|l| l.project_into_crop(settings.crop))
            .collect()
    } else {
        settings.layers.clone()
    }
}

/// Point-sample a linear RGB buffer onto a grid whose long edge is at most `max_edge` (same
/// sampling as the GPU linear kernel's decimated output).
fn decimate_linear(pixels: &[f32], w: u32, h: u32, max_edge: u32) -> LinearImage {
    let step = w.max(h).div_ceil(max_edge.max(1)).max(1);
    if step == 1 {
        return LinearImage::new(w, h, pixels.to_vec());
    }
    let (lw, lh) = (w.div_ceil(step), h.div_ceil(step));
    let mut out = Vec::with_capacity((lw * lh * 3) as usize);
    for oy in 0..lh {
        let row = (oy * step) as usize * w as usize;
        for ox in 0..lw {
            let o = (row + (ox * step) as usize) * 3;
            out.extend_from_slice(&pixels[o..o + 3]);
        }
    }
    LinearImage::new(lw, lh, out)
}

/// How much of the edited float linear buffer a preview render must return with its BGRA8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearOutputNeed {
    /// Every pixel: HDR/EDR presentation, gamut soft-proof, archival export.
    Full,
    /// Only enough for scopes and HDR telemetry: a point-sampled proxy with this max long edge.
    /// Renders that need full linear data internally (privacy mirroring, HDR clipping) still
    /// compute it, but hand back the proxy.
    ScopeProxy(u32),
}

struct LinearCurveLut {
    table: Box<[f32; 4097]>,
    white_end: f32,
}

impl LinearCurveLut {
    fn build_composed(
        rgb_curve: Option<crate::tone_points::Curve<'_>>,
        ch_curve: Option<crate::tone_points::Curve<'_>>,
    ) -> Self {
        let mut table = Box::new([0.0f32; 4097]);
        for (i, slot) in table.iter_mut().enumerate() {
            let mut v = (i as f32) / 4096.0;
            if let Some(c) = rgb_curve {
                v = srgb_to_linear(c.eval(linear_to_srgb_exact(v)));
            }
            if let Some(c) = ch_curve {
                v = srgb_to_linear(c.eval(linear_to_srgb_exact(v)));
            }
            *slot = v;
        }
        let white_end = table[4096].max(0.05);
        Self { table, white_end }
    }

    #[inline(always)]
    fn eval(&self, v: f32) -> f32 {
        if v <= 0.0 {
            self.table[0]
        } else if v <= 1.0 {
            let pos = v * 4096.0;
            let i0 = (pos as usize).min(4095);
            let f = pos - i0 as f32;
            self.table[i0] + (self.table[i0 + 1] - self.table[i0]) * f
        } else {
            self.white_end * v
        }
    }
}

/// Soft shoulder roll-off starting at `knee` and asymptotically approaching `ceil`.
#[inline(always)]
fn soft_clip_at(x: f32, knee: f32, ceil: f32) -> f32 {
    if x <= knee {
        x
    } else {
        let range = (ceil - knee).max(1e-4);
        knee + range * ((x - knee) / (range + (x - knee)))
    }
}

/// Encode an edited float32 linear buffer into BGRA8 for SDR display:
/// - In HDR Mode + `hdr_visualize_headroom`: false-color stop bands (`+0..+1` cyan, `+1..+2` green,
///   `+2..+3` gold, `+3..+4` orange, `>+4` magenta) over a crisp SDR luminance base.
/// - In HDR Mode (preview): smooth luminance-preserving Reinhard-extended shoulder compressing
///   `0..hdr_peak` cleanly into SDR `0..1` so highlight detail stays visible on SDR monitors.
/// - In SDR Mode: standard `soft_clip` + sRGB encoding.
fn encode_linear_to_display_bgra(
    lin_buf: &[f32],
    w: usize,
    h: usize,
    settings: &EditSettings,
    params: &PrecomputedParams,
    hdr_visualize_headroom: bool,
) -> Vec<u8> {
    let mut bgra = vec![0u8; w * h * 4];
    let hdr_mode = settings.hdr_enabled;
    let hdr_peak = settings.hdr_peak_linear().max(1.01);
    let soft_sdr = !hdr_mode && params.apply_soft_clip;

    bgra.par_chunks_mut(w * 4)
        .zip(lin_buf.par_chunks(w * 3))
        .for_each(|(dst_row, src_row)| {
            for x in 0..w {
                let s = x * 3;
                let d = x * 4;
                let (mut r, mut g, mut b) = (src_row[s], src_row[s + 1], src_row[s + 2]);

                if hdr_mode && hdr_visualize_headroom {
                    let peak_c = r.max(g).max(b);
                    if peak_c > 1.005 {
                        let stops = peak_c.log2();
                        let (fr, fg, fb) = if stops < 1.0 {
                            (56u8, 189u8, 248u8) // +0..+1 stop: Cyan
                        } else if stops < 2.0 {
                            (52u8, 211u8, 153u8) // +1..+2 stops: Teal/Green
                        } else if stops < 3.0 {
                            (251u8, 191u8, 36u8) // +2..+3 stops: Gold
                        } else if stops < 4.0 {
                            (249u8, 115u8, 22u8) // +3..+4 stops: Orange
                        } else {
                            (232u8, 121u8, 249u8) // >+4 stops: Magenta
                        };
                        dst_row[d] = fb;
                        dst_row[d + 1] = fg;
                        dst_row[d + 2] = fr;
                        dst_row[d + 3] = 255;
                        continue;
                    } else {
                        // Desaturated SDR base so HDR stop bands stand out unmistakably
                        let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
                        let sr = linear_to_srgb_u8((luma * 0.65 + r * 0.35).clamp(0.0, 1.0));
                        let sg = linear_to_srgb_u8((luma * 0.65 + g * 0.35).clamp(0.0, 1.0));
                        let sb = linear_to_srgb_u8((luma * 0.65 + b * 0.35).clamp(0.0, 1.0));
                        dst_row[d] = sb;
                        dst_row[d + 1] = sg;
                        dst_row[d + 2] = sr;
                        dst_row[d + 3] = 255;
                        continue;
                    }
                }

                if hdr_mode {
                    // Perceptual HDR-to-SDR preview shoulder above 0.72 linear: keeps midtones &
                    // shadows untouched while compressing 0.72..hdr_peak cleanly into 0.72..1.0.
                    let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-6);
                    if luma > 0.72 {
                        let excess = luma - 0.72;
                        let max_ex = (hdr_peak - 0.72).max(0.28);
                        let mapped = 0.72 + 0.28 * (excess / (excess + max_ex * 0.42))
                            * ((max_ex + max_ex * 0.42) / max_ex);
                        let scale = (mapped.min(1.0) / luma).clamp(0.0, 1.0);
                        r *= scale;
                        g *= scale;
                        b *= scale;
                    }
                    // Gentle per-channel desaturation roll-off for extreme chromatic HDR highlights
                    let mx = r.max(g).max(b);
                    if mx > 1.0 {
                        let inv = 1.0 / mx;
                        r *= inv;
                        g *= inv;
                        b *= inv;
                    }
                } else if params.tone_mapping == ToneMappingMode::AgX {
                    let (ar, ag, ab) = agx_tonemap_linear(r, g, b);
                    r = ar;
                    g = ag;
                    b = ab;
                } else if soft_sdr && (r > 0.96 || g > 0.96 || b > 0.96) {
                    r = soft_clip(r);
                    g = soft_clip(g);
                    b = soft_clip(b);
                }

                dst_row[d] = linear_to_srgb_u8(b.clamp(0.0, 1.0));
                dst_row[d + 1] = linear_to_srgb_u8(g.clamp(0.0, 1.0));
                dst_row[d + 2] = linear_to_srgb_u8(r.clamp(0.0, 1.0));
                dst_row[d + 3] = 255;
            }
        });
    bgra
}

/// Apply projected `settings.layers` + `settings.redactions` onto a pre-rendered base BGRA8 buffer.
#[allow(dead_code)]
pub fn apply_post_layers_bgra(
    bgra: &mut [u8],
    w: u32,
    h: u32,
    settings: &EditSettings,
    overlay_layer_id: Option<crate::layer_id::LayerId>,
) {
    apply_post_layers_bgra_with_crop(
        bgra,
        w,
        h,
        settings,
        overlay_layer_id.map(|id| (id, MaskOverlayStyle::RubyRed)),
        true,
    );
}

/// Styled variant of `apply_post_layers_bgra` supporting Ruby / Green / White / Matte overlays.
pub fn apply_post_layers_bgra_styled(
    bgra: &mut [u8],
    w: u32,
    h: u32,
    settings: &EditSettings,
    overlay: Option<(crate::layer_id::LayerId, MaskOverlayStyle)>,
) {
    apply_post_layers_bgra_with_crop(bgra, w, h, settings, overlay, true);
}

fn apply_post_layers_bgra_with_crop(
    bgra: &mut [u8],
    w: u32,
    h: u32,
    settings: &EditSettings,
    overlay: Option<(crate::layer_id::LayerId, MaskOverlayStyle)>,
    apply_crop: bool,
) {
    let cropped = apply_crop && !settings.crop.is_full();
    if !settings.layers.is_empty() {
        if cropped {
            let projected: Vec<MaskLayer> = settings
                .layers
                .iter()
                .map(|l| l.project_into_crop(settings.crop))
                .collect();
            apply_mask_layers_bgra(bgra, w as usize, h as usize, &projected, overlay);
        } else {
            apply_mask_layers_bgra(bgra, w as usize, h as usize, &settings.layers, overlay);
        }
    }
    apply_global_anonymizer_bgra(bgra, w as usize, h as usize, settings);
    if !settings.redactions.is_empty() {
        if cropped {
            let projected: Vec<RedactRegion> = settings
                .redactions
                .iter()
                .filter_map(|r| r.project_into_crop(settings.crop))
                .collect();
            apply_redactions_bgra(bgra, w as usize, h as usize, &projected);
        } else {
            apply_redactions_bgra(bgra, w as usize, h as usize, &settings.redactions);
        }
    }
    if !settings.watermarks.is_empty() {
        let crop = cropped.then_some(settings.crop);
        apply_watermark_layers_bgra(bgra, w as usize, h as usize, &settings.watermarks, crop);
    }
}

/// O(1)-per-pixel sliding-window horizontal box blur parallelized across rows with Rayon.
/// Uses exact 32-bit fixed-point reciprocal multiplication instead of integer division.
fn box_blur_horizontal_bgra(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let stride = w * 4;
    let r = radius.min(w.saturating_sub(1));
    dst.par_chunks_mut(stride)
        .zip(src.par_chunks(stride))
        .for_each(|(d_row, s_row)| {
            let mut sb: u32 = 0;
            let mut sg: u32 = 0;
            let mut sr: u32 = 0;
            let init_end = (r + 1).min(w);
            for x in 0..init_end {
                let o = x * 4;
                sb += s_row[o] as u32;
                sg += s_row[o + 1] as u32;
                sr += s_row[o + 2] as u32;
            }
            let mut cnt = init_end as u32;

            for x in 0..w {
                let recip = (1u64 << 32).div_ceil(cnt as u64);
                let o = x * 4;
                d_row[o] = ((sb as u64 * recip) >> 32) as u8;
                d_row[o + 1] = ((sg as u64 * recip) >> 32) as u8;
                d_row[o + 2] = ((sr as u64 * recip) >> 32) as u8;
                d_row[o + 3] = 255;

                let add_x = x + r + 1;
                if add_x < w {
                    let ao = add_x * 4;
                    sb += s_row[ao] as u32;
                    sg += s_row[ao + 1] as u32;
                    sr += s_row[ao + 2] as u32;
                    cnt += 1;
                }
                if x >= r {
                    let rem_x = x - r;
                    let ro = rem_x * 4;
                    sb -= s_row[ro] as u32;
                    sg -= s_row[ro + 1] as u32;
                    sr -= s_row[ro + 2] as u32;
                    cnt -= 1;
                }
            }
        });
}

/// Zero-transpose, cache-friendly Rayon horizontal-band vertical sliding-window box blur (`BGRA8`).
fn box_blur_vertical_bgra(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let stride = w * 4;
    let r = radius.min(h.saturating_sub(1));
    let threads = rayon::current_num_threads().max(1);
    let band_h = h.div_ceil(threads * 2).max((2 * r + 1).max(64));

    dst.par_chunks_mut(band_h * stride)
        .enumerate()
        .for_each(|(band_idx, band_dst)| {
            let y0 = band_idx * band_h;
            let bh = band_dst.len() / stride;
            let mut sums = vec![[0u32; 3]; w];

            let init_lo = y0.saturating_sub(r);
            let init_hi = (y0 + r).min(h - 1);
            for sy in init_lo..=init_hi {
                let s_row = &src[sy * stride..(sy + 1) * stride];
                for (acc, px) in sums.iter_mut().zip(s_row.as_chunks::<4>().0.iter()) {
                    acc[0] += px[0] as u32;
                    acc[1] += px[1] as u32;
                    acc[2] += px[2] as u32;
                }
            }
            let mut cnt = (init_hi - init_lo + 1) as u32;

            for by in 0..bh {
                let y = y0 + by;
                let recip = (1u64 << 32).div_ceil(cnt as u64);
                let d_row = &mut band_dst[by * stride..(by + 1) * stride];
                for (d, acc) in d_row.as_chunks_mut::<4>().0.iter_mut().zip(sums.iter()) {
                    d[0] = ((acc[0] as u64 * recip) >> 32) as u8;
                    d[1] = ((acc[1] as u64 * recip) >> 32) as u8;
                    d[2] = ((acc[2] as u64 * recip) >> 32) as u8;
                    d[3] = 255;
                }

                let add_y = y + r + 1;
                if add_y < h {
                    let s_row = &src[add_y * stride..(add_y + 1) * stride];
                    for (acc, px) in sums.iter_mut().zip(s_row.as_chunks::<4>().0.iter()) {
                        acc[0] += px[0] as u32;
                        acc[1] += px[1] as u32;
                        acc[2] += px[2] as u32;
                    }
                    cnt += 1;
                }
                if y >= r {
                    let rem_y = y - r;
                    let s_row = &src[rem_y * stride..(rem_y + 1) * stride];
                    for (acc, px) in sums.iter_mut().zip(s_row.as_chunks::<4>().0.iter()) {
                        acc[0] -= px[0] as u32;
                        acc[1] -= px[1] as u32;
                        acc[2] -= px[2] as u32;
                    }
                    cnt -= 1;
                }
            }
        });
}

/// Fast separable O(1)-per-pixel Rayon box blur on a BGRA8 buffer (1 temp buffer, zero transposes).
fn fast_box_blur_bgra(buf: &mut [u8], w: usize, h: usize, radius: usize, passes: usize) {
    if w < 2 || h < 2 || radius == 0 {
        return;
    }
    let mut tmp = vec![0u8; w * h * 4];
    for _ in 0..passes {
        box_blur_horizontal_bgra(buf, &mut tmp, w, h, radius);
        box_blur_vertical_bgra(&tmp, buf, w, h, radius);
    }
}

/// Apply local detail (clarity/sharpness), anonymizer & overlay portions of `MaskLayer`
/// (used when linear tonal adjustments were already applied in full linear float space).
fn apply_mask_anon_and_overlay_bgra(
    bgra: &mut [u8],
    w: usize,
    h: usize,
    layers: &[MaskLayer],
    overlay: Option<(crate::layer_id::LayerId, MaskOverlayStyle)>,
) {
    apply_mask_layers_bgra_impl(bgra, w, h, layers, overlay, false);
}

/// Apply non-destructive local adjustment & anonymizer mask layers onto rendered BGRA8.
fn apply_mask_layers_bgra(
    bgra: &mut [u8],
    w: usize,
    h: usize,
    layers: &[MaskLayer],
    overlay: Option<(crate::layer_id::LayerId, MaskOverlayStyle)>,
) {
    apply_mask_layers_bgra_impl(bgra, w, h, layers, overlay, true);
}

fn apply_mask_layers_bgra_impl(
    bgra: &mut [u8],
    w: usize,
    h: usize,
    layers: &[MaskLayer],
    overlay: Option<(crate::layer_id::LayerId, MaskOverlayStyle)>,
    apply_tonal: bool,
) {
    if w < 2 || h < 2 {
        return;
    }
    let to_lin = srgb_u8_to_linear_lut();
    let stride = w * 4;
    let overlay_layer_id = overlay.map(|(id, _)| id);
    let overlay_style = overlay.map(|(_, st)| st).unwrap_or(MaskOverlayStyle::RubyRed);

    for layer in layers {
        let show_overlay = overlay_layer_id == Some(layer.id)
            && !matches!(layer.kind, MaskKind::Global | MaskKind::Lut);
        let needs_tonal = apply_tonal && layer.enabled && layer.has_tonal_adjustments();
        let needs_local_detail =
            layer.enabled && (layer.clarity.abs() > 0.5 || layer.sharpness > 0.5);
        let needs_lut = layer.enabled
            && layer.kind == MaskKind::Lut
            && layer.lut_path.is_some()
            && layer.opacity > 0.002;
        let needs_anon = layer.is_active_anonymizer();
        if !needs_tonal && !needs_local_detail && !needs_lut && !needs_anon && !show_overlay {
            continue;
        }

        // 0. External `.cube` 3D/1D LUT layer (blended in sRGB space by layer opacity)
        if needs_lut
            && let Some(ref lp) = layer.lut_path
            && let Some(lut) = load_cube_lut_cached(Path::new(lp))
        {
            let op = layer.opacity.clamp(0.0, 1.0);
            let inv = 1.0 - op;
            bgra.par_chunks_mut(4096 * 4).for_each(|chunk| {
                for px in chunk.chunks_exact_mut(4) {
                    let r = px[2] as f32 / 255.0;
                    let g = px[1] as f32 / 255.0;
                    let b = px[0] as f32 / 255.0;
                    let (lr, lg, lb) = lut.sample_rgb(r, g, b);
                    px[2] = ((r * inv + lr * op) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
                    px[1] = ((g * inv + lg * op) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
                    px[0] = ((b * inv + lb * op) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
                }
            });
            if !needs_tonal && !needs_local_detail && !needs_anon && !show_overlay {
                continue;
            }
        }

        let mask = layer.rasterize_mask_with_context(layers, w, h, None, Some(bgra));

        // 1. Masked local tonal & color adjustments (fallback path when working from cached BGRA8)
        if needs_tonal {
            let local_settings = layer.to_edit_settings();
            let params = PrecomputedParams::from_settings(&local_settings);
            bgra.par_chunks_mut(stride)
                .zip(mask.par_chunks(w))
                .for_each(|(row_bgra, row_mask)| {
                    for x in 0..w {
                        let a = row_mask[x];
                        if a <= 0.002 {
                            continue;
                        }
                        let o = x * 4;
                        let lr = to_lin[row_bgra[o + 2] as usize];
                        let lg = to_lin[row_bgra[o + 1] as usize];
                        let lb = to_lin[row_bgra[o] as usize];
                        let (nr, ng, nb) = process_pixel(lr, lg, lb, &params);
                        let ar = linear_to_srgb_u8(nr) as f32;
                        let ag = linear_to_srgb_u8(ng) as f32;
                        let ab = linear_to_srgb_u8(nb) as f32;
                        let inv = 1.0 - a;
                        row_bgra[o] = (row_bgra[o] as f32 * inv + ab * a).round().clamp(0.0, 255.0)
                            as u8;
                        row_bgra[o + 1] = (row_bgra[o + 1] as f32 * inv + ag * a)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        row_bgra[o + 2] = (row_bgra[o + 2] as f32 * inv + ar * a)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                    }
                });
        }

        // 1b. Masked local Detail (Clarity & Sharpness) applied in sRGB space inside the mask bbox
        if needs_local_detail {
            let mut min_x = w;
            let mut min_y = h;
            let mut max_x = 0usize;
            let mut max_y = 0usize;
            for y in 0..h {
                let row = y * w;
                for x in 0..w {
                    if mask[row + x] > 0.005 {
                        min_x = min_x.min(x);
                        max_x = max_x.max(x);
                        min_y = min_y.min(y);
                        max_y = max_y.max(y);
                    }
                }
            }
            if min_x <= max_x && min_y <= max_y {
                let pad = (((w.min(h) as f32 * 0.02).round() as usize).clamp(4, 32))
                    .max(if layer.sharpness > 0.5 { 4 } else { 0 });
                let x0 = min_x.saturating_sub(pad);
                let y0 = min_y.saturating_sub(pad);
                let x1 = (max_x + 1 + pad).min(w);
                let y1 = (max_y + 1 + pad).min(h);
                let rw = x1 - x0;
                let rh = y1 - y0;
                if rw >= 4 && rh >= 4 {
                    let mut patch = vec![0u8; rw * rh * 4];
                    for y in 0..rh {
                        let src_off = (y0 + y) * stride + x0 * 4;
                        let dst_off = y * rw * 4;
                        patch[dst_off..dst_off + rw * 4]
                            .copy_from_slice(&bgra[src_off..src_off + rw * 4]);
                    }
                    if layer.clarity.abs() > 0.5 {
                        apply_multiscale_clarity_bgra(&mut patch, rw, rh, layer.clarity);
                    }
                    if layer.sharpness > 0.5 {
                        apply_sharpness_pass_bgra(&mut patch, rw, rh, layer.sharpness);
                    }
                    let blend_y0 = min_y;
                    let blend_y1 = (max_y + 1).min(h);
                    bgra[blend_y0 * stride..blend_y1 * stride]
                        .par_chunks_mut(stride)
                        .enumerate()
                        .for_each(|(i, dst_row)| {
                            let gy = blend_y0 + i;
                            let mask_row = gy * w;
                            let patch_row = (gy - y0) * rw * 4;
                            for gx in min_x..=max_x {
                                let a = mask[mask_row + gx];
                                if a <= 0.004 {
                                    continue;
                                }
                                let inv = 1.0 - a;
                                let d_off = gx * 4;
                                let p_off = patch_row + (gx - x0) * 4;
                                dst_row[d_off] =
                                    (dst_row[d_off] as f32 * inv + patch[p_off] as f32 * a).round()
                                        as u8;
                                dst_row[d_off + 1] =
                                    (dst_row[d_off + 1] as f32 * inv + patch[p_off + 1] as f32 * a)
                                        .round() as u8;
                                dst_row[d_off + 2] =
                                    (dst_row[d_off + 2] as f32 * inv + patch[p_off + 2] as f32 * a)
                                        .round() as u8;
                            }
                        });
                }
            }
        }

        // 2. Masked Anonymizer: SwiftUI's Redact chain through this layer's mask.
        if needs_anon && let Some(anon) = layer.anonymizer_settings() {
            crate::anonymizer::apply_anonymizer_bgra(
                bgra,
                w,
                h,
                &anon,
                Some(&mask),
                &crate::anonymizer::RedactFrame::identity(w, h),
            );
        }

        // 3. Optional Mask Overlay preview (Edit viewport only — Ruby / Green / White / Matte)
        if show_overlay {
            bgra.par_chunks_mut(stride)
                .zip(mask.par_chunks(w))
                .for_each(|(row_bgra, row_mask)| {
                    match overlay_style {
                        MaskOverlayStyle::AlphaMatte => {
                            for x in 0..w {
                                let v = (row_mask[x].clamp(0.0, 1.0) * 255.0).round() as u8;
                                let o = x * 4;
                                row_bgra[o] = v;
                                row_bgra[o + 1] = v;
                                row_bgra[o + 2] = v;
                            }
                        }
                        MaskOverlayStyle::RubyRed
                        | MaskOverlayStyle::Green
                        | MaskOverlayStyle::White => {
                            let (tb, tg, tr, alpha_scale) = match overlay_style {
                                MaskOverlayStyle::RubyRed => (40.0f32, 35.0f32, 235.0f32, 0.42f32),
                                MaskOverlayStyle::Green => (55.0f32, 225.0f32, 60.0f32, 0.42f32),
                                MaskOverlayStyle::White => (255.0f32, 255.0f32, 255.0f32, 0.48f32),
                                MaskOverlayStyle::AlphaMatte => unreachable!(),
                            };
                            for x in 0..w {
                                let a = row_mask[x] * alpha_scale;
                                if a <= 0.005 {
                                    continue;
                                }
                                let o = x * 4;
                                let inv = 1.0 - a;
                                row_bgra[o] = (row_bgra[o] as f32 * inv + tb * a).round() as u8;
                                row_bgra[o + 1] =
                                    (row_bgra[o + 1] as f32 * inv + tg * a).round() as u8;
                                row_bgra[o + 2] =
                                    (row_bgra[o + 2] as f32 * inv + tr * a).round() as u8;
                            }
                        }
                    }
                });
        }
    }
}

/// Deterministic fast hash for seeded Redact Anonymizer cell/color noise.
fn redact_cell_hash(cx: i32, cy: i32, seed: u32, channel: u32) -> f32 {
    let mut h = (cx as u32).wrapping_mul(374_761_393)
        ^ (cy as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519)
        ^ channel.wrapping_mul(3_266_489_917);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    // Map to -1.0..=1.0
    ((h as f32) / (u32::MAX as f32)) * 2.0 - 1.0
}

/// Cached decoded RGBA8 PNG logo image for live interactive WatermarkLayer preview.
pub(crate) fn load_watermark_logo_cached(path: &Path) -> Option<std::sync::Arc<image::RgbaImage>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::SystemTime;

    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Option<SystemTime>, Arc<image::RgbaImage>)>>> =
        OnceLock::new();
    let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some((cached_mtime, img)) = guard.get(path)
        && *cached_mtime == mtime
    {
        return Some(Arc::clone(img));
    }
    let img = Arc::new(image::open(path).ok()?.to_rgba8());
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 16 {
            guard.clear();
        }
        guard.insert(path.to_path_buf(), (mtime, Arc::clone(&img)));
    }
    Some(img)
}

fn wm_layer_origins(
    iw: i32,
    ih: i32,
    bw: i32,
    bh: i32,
    margin: i32,
    pos: WatermarkLayerPos,
) -> Vec<(i32, i32)> {
    match pos {
        WatermarkLayerPos::TopLeft => vec![(margin, margin)],
        WatermarkLayerPos::TopRight => vec![((iw - bw - margin).max(4), margin)],
        WatermarkLayerPos::BottomLeft => vec![(margin, (ih - bh - margin).max(4))],
        WatermarkLayerPos::BottomRight => {
            vec![((iw - bw - margin).max(4), (ih - bh - margin).max(4))]
        }
        WatermarkLayerPos::Center => vec![(((iw - bw) / 2).max(4), ((ih - bh) / 2).max(4))],
        WatermarkLayerPos::Tiled => {
            let mut pts = Vec::with_capacity(9);
            for gy in 0..3 {
                for gx in 0..3 {
                    let cx = ((iw * (gx * 2 + 1)) / 6) - bw / 2;
                    let cy = ((ih * (gy * 2 + 1)) / 6) - bh / 2;
                    pts.push((cx.clamp(4, (iw - bw).max(4)), cy.clamp(4, (ih - bh).max(4))));
                }
            }
            pts
        }
    }
}

/// Apply non-destructive per-photo watermark layers (up to 4, placed relative to crop) onto BGRA8.
pub fn apply_watermark_layers_bgra(
    bgra: &mut [u8],
    w: usize,
    h: usize,
    watermarks: &[WatermarkLayer],
    crop: Option<CropRect>,
) {
    if w < 32 || h < 32 || watermarks.is_empty() {
        return;
    }
    crate::swift_watermarks::render_library_watermarks(bgra, w, h, watermarks, crop);
    let iw = w as i32;
    let ih = h as i32;
    let margin = ((w.max(h) as f32) * 0.025).round() as i32;

    for wm in watermarks.iter().filter(|wm| wm.library.is_none()).take(4) {
        if !wm.enabled || wm.opacity <= 0.01 {
            continue;
        }
        let op = if wm.position == WatermarkLayerPos::Tiled {
            (wm.opacity * 0.55).clamp(0.05, 0.75)
        } else {
            wm.opacity.clamp(0.05, 1.0)
        };

        if let Some(ref img_path) = wm.image_path
            && !img_path.trim().is_empty()
            && let Some(logo_src) = load_watermark_logo_cached(Path::new(img_path))
        {
            let target_w = ((w.min(h) as f32) * wm.scale.clamp(0.05, 0.50))
                .round()
                .max(16.0) as u32;
            let (sw, sh) = logo_src.dimensions();
            if sw == 0 || sh == 0 {
                continue;
            }
            let aspect = sh as f32 / sw as f32;
            let lw = target_w.min(w as u32).max(8) as usize;
            let lh = ((lw as f32 * aspect).round() as usize).min(h).max(4);
            let origins = wm_layer_origins(iw, ih, lw as i32, lh as i32, margin, wm.position);
            for (ox, oy) in origins {
                for ly in 0..lh {
                    let dy = oy + ly as i32;
                    if dy < 0 || dy >= ih {
                        continue;
                    }
                    let sy = ((ly as f32 / lh as f32) * (sh as f32 - 1.0)).round() as u32;
                    for lx in 0..lw {
                        let dx = ox + lx as i32;
                        if dx < 0 || dx >= iw {
                            continue;
                        }
                        let sx = ((lx as f32 / lw as f32) * (sw as f32 - 1.0)).round() as u32;
                        let spx = logo_src.get_pixel(sx.min(sw - 1), sy.min(sh - 1)).0;
                        let a = (spx[3] as f32 / 255.0) * op;
                        if a <= 0.002 {
                            continue;
                        }
                        let inv = 1.0 - a;
                        let o = ((dy as usize) * w + (dx as usize)) * 4;
                        bgra[o] = (bgra[o] as f32 * inv + spx[2] as f32 * a).round() as u8;
                        bgra[o + 1] = (bgra[o + 1] as f32 * inv + spx[1] as f32 * a).round() as u8;
                        bgra[o + 2] = (bgra[o + 2] as f32 * inv + spx[0] as f32 * a).round() as u8;
                    }
                }
            }
            continue;
        }

        let text = wm.text.trim();
        if text.is_empty() {
            continue;
        }
        let chars: Vec<char> = text.chars().collect();
        let max_dim = w.max(h) as f32;
        let base_scale = (max_dim / 520.0) * (wm.scale.clamp(0.05, 0.50) / 0.18);
        let scale = (base_scale.round() as i32).clamp(1, 16);
        let glyph_h = 7 * scale;
        let advance = 6 * scale;
        let total_w = (chars.len() as i32) * advance - scale;
        let origins = wm_layer_origins(iw, ih, total_w, glyph_h, margin, wm.position);
        let shadow_alpha = (op * 0.65).clamp(0.05, 0.8);
        let shadow_off = (scale / 2).max(1);

        let blend_bgra = |buf: &mut [u8], x: i32, y: i32, fg: [u8; 3], a: f32| {
            if x < 0 || y < 0 || x >= iw || y >= ih {
                return;
            }
            let o = ((y as usize) * w + (x as usize)) * 4;
            let inv = 1.0 - a;
            buf[o] = (buf[o] as f32 * inv + fg[2] as f32 * a).round() as u8;
            buf[o + 1] = (buf[o + 1] as f32 * inv + fg[1] as f32 * a).round() as u8;
            buf[o + 2] = (buf[o + 2] as f32 * inv + fg[0] as f32 * a).round() as u8;
        };

        for (ox, oy) in origins {
            for (ci, &ch) in chars.iter().enumerate() {
                let bitmap = crate::export::glyph_5x7(ch);
                let gx = ox + (ci as i32) * advance;
                for (row_idx, &row_bits) in bitmap.iter().enumerate() {
                    for col_idx in 0..5 {
                        if (row_bits >> (4 - col_idx)) & 1 != 0 {
                            for sy in 0..scale {
                                for sx in 0..scale {
                                    let px_x = gx + col_idx * scale + sx;
                                    let px_y = oy + (row_idx as i32) * scale + sy;
                                    blend_bgra(
                                        bgra,
                                        px_x + shadow_off,
                                        px_y + shadow_off,
                                        [0, 0, 0],
                                        shadow_alpha,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            for (ci, &ch) in chars.iter().enumerate() {
                let bitmap = crate::export::glyph_5x7(ch);
                let gx = ox + (ci as i32) * advance;
                for (row_idx, &row_bits) in bitmap.iter().enumerate() {
                    for col_idx in 0..5 {
                        if (row_bits >> (4 - col_idx)) & 1 != 0 {
                            for sy in 0..scale {
                                for sx in 0..scale {
                                    let px_x = gx + col_idx * scale + sx;
                                    let px_y = oy + (row_idx as i32) * scale + sy;
                                    blend_bgra(bgra, px_x, px_y, [255, 255, 255], op);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Apply non-destructive privacy redactions (Square/Hexagon/Triangle Mosaic with optional noise,
/// desaturation & post-mosaic blur; resolution-scaled multi-pass Blur; or Blackout) onto BGRA8.
/// SwiftUI's global anonymizer: the whole frame through the Redact chain (or black).
fn apply_global_anonymizer_bgra(bgra: &mut [u8], w: usize, h: usize, settings: &EditSettings) {
    if let Some(anon) = settings.anonymizer.as_ref().filter(|a| a.renders()) {
        crate::anonymizer::apply_anonymizer_bgra(
            bgra,
            w,
            h,
            anon,
            None,
            &crate::anonymizer::RedactFrame::identity(w, h),
        );
    }
}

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
                // Strength-scaled cell size (proportionally scales to full-res exports without small cap)
                let base_cell = (min_dim as f32 * (0.04 + 0.14 * reg.strength)).round() as usize;
                let cell = base_cell.max(4);
                let s = cell as f32;
                let inv_s = 1.0 / s;
                let row_h = (s * 0.866).max(2.0);
                let inv_row_h = 1.0 / row_h;

                // Flat 2D cell grid instead of per-pixel HashMap hashing
                let (grid_cols, grid_rows) = match reg.mosaic_shape {
                    MosaicShape::Square => (rw.div_ceil(cell) + 1, rh.div_ceil(cell) + 1),
                    MosaicShape::Hexagon => (
                        ((rw as f32 + s * 0.5) * inv_s).ceil() as usize + 2,
                        (rh as f32 * inv_row_h).ceil() as usize + 2,
                    ),
                    MosaicShape::Triangle => ((rw.div_ceil(cell) + 1) * 2 + 2, rh.div_ceil(cell) + 1),
                };
                let mut cell_sums = vec![(0u64, 0u64, 0u64, 0u64); grid_cols * grid_rows];

                let cell_id = |px_x: usize, px_y: usize| -> (usize, usize) {
                    let lx = (px_x - x0) as f32;
                    let ly = (px_y - y0) as f32;
                    match reg.mosaic_shape {
                        MosaicShape::Square => ((lx * inv_s) as usize, (ly * inv_s) as usize),
                        MosaicShape::Hexagon => {
                            let ry = (ly * inv_row_h) as usize;
                            let offset = if ry & 1 != 0 { s * 0.5 } else { 0.0 };
                            let rx = ((lx + offset) * inv_s) as usize;
                            (rx, ry)
                        }
                        MosaicShape::Triangle => {
                            let cx = (lx * inv_s) as usize;
                            let cy = (ly * inv_s) as usize;
                            let fx = (lx * inv_s) - cx as f32;
                            let fy = (ly * inv_s) - cy as f32;
                            let upper = if (cx + cy) & 1 == 0 {
                                fx + fy > 1.0
                            } else {
                                fx > fy
                            };
                            (cx * 2 + usize::from(upper), cy)
                        }
                    }
                };

                for y in y0..y1 {
                    let row = y * stride;
                    for x in x0..x1 {
                        let (cx, cy) = cell_id(x, y);
                        let gidx = cy * grid_cols + cx;
                        let o = row + x * 4;
                        let entry = &mut cell_sums[gidx];
                        entry.0 += bgra[o] as u64;
                        entry.1 += bgra[o + 1] as u64;
                        entry.2 += bgra[o + 2] as u64;
                        entry.3 += 1;
                    }
                }

                let mut cell_colors = vec![(0u8, 0u8, 0u8); grid_cols * grid_rows];
                for cy in 0..grid_rows {
                    let row_base = cy * grid_cols;
                    for cx in 0..grid_cols {
                        let (sb, sg, sr, cnt) = cell_sums[row_base + cx];
                        if cnt == 0 {
                            continue;
                        }
                        let mut fb = (sb / cnt) as f32;
                        let mut fg = (sg / cnt) as f32;
                        let mut fr = (sr / cnt) as f32;
                        if reg.desaturate {
                            let luma = 0.2126 * fr + 0.7152 * fg + 0.0722 * fb;
                            fr = luma;
                            fg = luma;
                            fb = luma;
                        }
                        if reg.color_noise > 0.01 {
                            let amp = reg.color_noise * 55.0;
                            fr = (fr + redact_cell_hash(cx as i32, cy as i32, reg.seed, 1) * amp)
                                .clamp(0.0, 255.0);
                            fg = (fg + redact_cell_hash(cx as i32, cy as i32, reg.seed, 2) * amp)
                                .clamp(0.0, 255.0);
                            fb = (fb + redact_cell_hash(cx as i32, cy as i32, reg.seed, 3) * amp)
                                .clamp(0.0, 255.0);
                        }
                        cell_colors[row_base + cx] =
                            (fb.round() as u8, fg.round() as u8, fr.round() as u8);
                    }
                }

                for y in y0..y1 {
                    let row = y * stride;
                    for x in x0..x1 {
                        let (cx, cy) = cell_id(x, y);
                        let (ab, ag, ar) = cell_colors[cy * grid_cols + cx];
                        let o = row + x * 4;
                        bgra[o] = ab;
                        bgra[o + 1] = ag;
                        bgra[o + 2] = ar;
                    }
                }

                if reg.blur_after_mosaic {
                    let radius = (cell / 3).max(2);
                    let mut patch = vec![0u8; rw * rh * 4];
                    for y in 0..rh {
                        let src_off = (y0 + y) * stride + x0 * 4;
                        let dst_off = y * rw * 4;
                        patch[dst_off..dst_off + rw * 4]
                            .copy_from_slice(&bgra[src_off..src_off + rw * 4]);
                    }
                    fast_box_blur_bgra(&mut patch, rw, rh, radius, 2);
                    for y in 0..rh {
                        let dst_off = (y0 + y) * stride + x0 * 4;
                        let src_off = y * rw * 4;
                        bgra[dst_off..dst_off + rw * 4]
                            .copy_from_slice(&patch[src_off..src_off + rw * 4]);
                    }
                }
            }
            RedactStyle::Blur => {
                // Fast O(1)-per-pixel 3-pass separable box blur, scaled proportionally to region
                // size and strength without an artificial 36px/512px export cap.
                let radius = ((min_dim as f32 * (0.04 + 0.10 * reg.strength)).round() as usize)
                    .max(3)
                    .min(rw.max(rh));
                let mut patch = vec![0u8; rw * rh * 4];
                for y in 0..rh {
                    let src_off = (y0 + y) * stride + x0 * 4;
                    let dst_off = y * rw * 4;
                    patch[dst_off..dst_off + rw * 4]
                        .copy_from_slice(&bgra[src_off..src_off + rw * 4]);
                }
                fast_box_blur_bgra(&mut patch, rw, rh, radius, 3);
                if reg.desaturate {
                    for px in patch.chunks_exact_mut(4) {
                        let luma = (0.2126 * px[2] as f32
                            + 0.7152 * px[1] as f32
                            + 0.0722 * px[0] as f32)
                            .round() as u8;
                        px[0] = luma;
                        px[1] = luma;
                        px[2] = luma;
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

/// Resolution-normalized multi-scale local midtone contrast (true Clarity, not 3×3 sharpen).
fn apply_multiscale_clarity_bgra(bgra: &mut [u8], w: usize, h: usize, clarity: f32) {
    if w < 4 || h < 4 || clarity.abs() <= 0.5 {
        return;
    }
    // Scale radius proportionally to image dimension (~1.4% of shorter edge) so preview matches full-res export
    let radius = ((w.min(h) as f32 * 0.014).round() as usize).clamp(4, 48);
    let mut blurred = bgra.to_vec();
    fast_box_blur_bgra(&mut blurred, w, h, radius, 2);

    let amount = (clarity / 100.0) * 0.65;
    // Precompute midtone bell gain LUT over integer luma 0..=255 (zero per-pixel powf)
    let mut gain_lut = [0.0f32; 256];
    for (i, slot) in gain_lut.iter_mut().enumerate() {
        let luma = i as f32 / 255.0;
        *slot = amount * (4.0 * luma * (1.0 - luma)).powf(0.8);
    }

    bgra.par_chunks_mut(4096 * 4)
        .zip(blurred.par_chunks(4096 * 4))
        .for_each(|(dst_chunk, blur_chunk)| {
            for (d, b) in dst_chunk.chunks_exact_mut(4).zip(blur_chunk.chunks_exact(4)) {
                let luma_i = ((54u32 * d[2] as u32 + 183u32 * d[1] as u32 + 19u32 * d[0] as u32)
                    >> 8) as usize;
                let gain = gain_lut[luma_i];
                for ch in 0..3 {
                    let cur = d[ch] as f32;
                    let low = b[ch] as f32;
                    d[ch] = (cur + (cur - low) * gain).round().clamp(0.0, 255.0) as u8;
                }
            }
        });
}

/// Fast 3×3 unsharp mask sharpening pass in BGRA8.
fn apply_sharpness_pass_bgra(bgra: &mut [u8], w: usize, h: usize, sharpness: f32) {
    if w < 3 || h < 3 || sharpness <= 0.5 {
        return;
    }
    let src = bgra.to_vec();
    let sharp_amount = (sharpness / 100.0) * 1.15;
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
                    let adjusted = center + (center - avg) * sharp_amount;
                    row[c + ch] = adjusted.round().clamp(0.0, 255.0) as u8;
                }
            }
        });
}

/// Film-style warm red-orange Halation & neutral optical Bloom around bright highlights.
fn apply_halation_bloom_bgra(bgra: &mut [u8], w: usize, h: usize, halation: f32, bloom: f32) {
    if w < 4 || h < 4 {
        return;
    }
    let mut hi_mask = vec![0u8; w * h * 4];
    hi_mask
        .par_chunks_mut(4096 * 4)
        .zip(bgra.par_chunks(4096 * 4))
        .for_each(|(dst, src)| {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                let luma = 0.2126 * s[2] as f32 + 0.7152 * s[1] as f32 + 0.0722 * s[0] as f32;
                let excess = ((luma - 188.0) / 67.0).clamp(0.0, 1.0);
                let w_hi = excess * excess;
                d[0] = (s[0] as f32 * w_hi).round() as u8;
                d[1] = (s[1] as f32 * w_hi).round() as u8;
                d[2] = (s[2] as f32 * w_hi).round() as u8;
                d[3] = 255;
            }
        });

    let radius = ((w.min(h) as f32 * 0.018).round() as usize).clamp(4, 40);
    fast_box_blur_bgra(&mut hi_mask, w, h, radius, 2);

    let hal = (halation / 100.0) * 0.85;
    let blm = (bloom / 100.0) * 0.65;
    bgra.par_chunks_mut(4096 * 4)
        .zip(hi_mask.par_chunks(4096 * 4))
        .for_each(|(dst, glow)| {
            for (d, g) in dst.chunks_exact_mut(4).zip(glow.chunks_exact(4)) {
                let glow_luma = 0.2126 * g[2] as f32 + 0.7152 * g[1] as f32 + 0.0722 * g[0] as f32;
                let add_r = g[2] as f32 * blm + glow_luma * hal * 1.15;
                let add_g = g[1] as f32 * blm + glow_luma * hal * 0.32;
                let add_b = g[0] as f32 * blm + glow_luma * hal * 0.06;
                // Screen-like highlight roll-off so glow never hard-clips unnaturally
                d[2] = (d[2] as f32 + add_r * (1.0 - d[2] as f32 / 290.0))
                    .round()
                    .clamp(0.0, 255.0) as u8;
                d[1] = (d[1] as f32 + add_g * (1.0 - d[1] as f32 / 290.0))
                    .round()
                    .clamp(0.0, 255.0) as u8;
                d[0] = (d[0] as f32 + add_b * (1.0 - d[0] as f32 / 290.0))
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        });
}

/// Deterministic organic film grain weighted strongest in midtones (no frame flicker during drags).
fn apply_film_grain_bgra(bgra: &mut [u8], w: usize, h: usize, amount: f32, size: f32) {
    if w == 0 || h == 0 || amount <= 0.5 {
        return;
    }
    let strength = (amount / 100.0) * 28.0;
    let cell = ((size / 100.0) * 3.0 + 1.0).round() as usize;
    let stride = w * 4;
    bgra.par_chunks_mut(stride)
        .enumerate()
        .for_each(|(y, row)| {
            let gy = (y / cell) as u32;
            for x in 0..w {
                let gx = (x / cell) as u32;
                // Fast deterministic integer hash -> approximate Gaussian in [-1, 1]
                let mut h1 = gx.wrapping_mul(374761393).wrapping_add(gy.wrapping_mul(668265263));
                h1 = (h1 ^ (h1 >> 13)).wrapping_mul(1274126177);
                let u1 = ((h1 ^ (h1 >> 16)) & 0xFFFF) as f32 / 65535.0;
                let mut h2 = (gx ^ 0x9E37)
                    .wrapping_mul(2246822519)
                    .wrapping_add((gy ^ 0x85EB).wrapping_mul(3266489917));
                h2 = (h2 ^ (h2 >> 13)).wrapping_mul(668265263);
                let u2 = ((h2 ^ (h2 >> 16)) & 0xFFFF) as f32 / 65535.0;
                let n = (u1 + u2 - 1.0) * strength;

                let o = x * 4;
                let luma = (0.2126 * row[o + 2] as f32
                    + 0.7152 * row[o + 1] as f32
                    + 0.0722 * row[o] as f32)
                    / 255.0;
                let mid_w = 0.25 + 0.75 * (4.0 * luma * (1.0 - luma));
                let delta = n * mid_w;
                row[o] = (row[o] as f32 + delta).round().clamp(0.0, 255.0) as u8;
                row[o + 1] = (row[o + 1] as f32 + delta).round().clamp(0.0, 255.0) as u8;
                row[o + 2] = (row[o + 2] as f32 + delta).round().clamp(0.0, 255.0) as u8;
            }
        });
}

/// Reference neutral daylight Kelvin corresponding to `temperature == 0.0`.
pub const DEFAULT_REFERENCE_KELVIN: f32 = 5500.0;
const MIRED_PER_TEMP_UNIT: f32 = 1.5;

/// Robertson (1968) CIE 1960 UCS Planckian locus isotherm table: `[mired, u, v, slope]`.
const ROBERTSON_ISOTHERMS: [[f64; 4]; 31] = [
    [0.0, 0.18006, 0.26352, -0.24341],
    [10.0, 0.18066, 0.26589, -0.25479],
    [20.0, 0.18133, 0.26846, -0.26876],
    [30.0, 0.18208, 0.27119, -0.28539],
    [40.0, 0.18293, 0.27407, -0.30470],
    [50.0, 0.18388, 0.27709, -0.32675],
    [60.0, 0.18494, 0.28021, -0.35156],
    [70.0, 0.18611, 0.28342, -0.37915],
    [80.0, 0.18740, 0.28668, -0.40955],
    [90.0, 0.18880, 0.28997, -0.44278],
    [100.0, 0.19032, 0.29326, -0.47888],
    [125.0, 0.19462, 0.30141, -0.58204],
    [150.0, 0.19962, 0.30921, -0.70471],
    [175.0, 0.20525, 0.31647, -0.84901],
    [200.0, 0.21142, 0.32312, -1.0182],
    [225.0, 0.21807, 0.32909, -1.2168],
    [250.0, 0.22511, 0.33439, -1.4512],
    [275.0, 0.23247, 0.33904, -1.7298],
    [300.0, 0.24010, 0.34308, -2.0637],
    [325.0, 0.24792, 0.34655, -2.4681],
    [350.0, 0.25591, 0.34951, -2.9641],
    [375.0, 0.26400, 0.35200, -3.5814],
    [400.0, 0.27218, 0.35407, -4.3633],
    [425.0, 0.28039, 0.35577, -5.3762],
    [450.0, 0.28863, 0.35714, -6.7262],
    [475.0, 0.29685, 0.35823, -8.5955],
    [500.0, 0.30505, 0.35907, -11.324],
    [525.0, 0.31320, 0.35968, -15.628],
    [550.0, 0.32129, 0.36011, -23.325],
    [575.0, 0.32931, 0.36038, -40.770],
    [600.0, 0.33724, 0.36051, -116.45],
];

/// Convert our relative temperature slider (`-100..=100`) to physical Kelvin (`2000..=50000`)
/// using mired spacing around `DEFAULT_REFERENCE_KELVIN` (5500K).
pub fn temperature_slider_to_kelvin(slider: f32) -> f32 {
    let ref_mired = 1_000_000.0 / DEFAULT_REFERENCE_KELVIN;
    let target_mired = (ref_mired - slider * MIRED_PER_TEMP_UNIT).clamp(20.0, 500.0);
    (1_000_000.0 / target_mired).clamp(2000.0, 50000.0)
}

fn kelvin_tint_to_xy(kelvin: f64, tint: f64) -> (f64, f64) {
    let mired = (1_000_000.0 / kelvin.clamp(2000.0, 50000.0)).clamp(1.0, 600.0);
    let idx = ROBERTSON_ISOTHERMS
        .iter()
        .skip(1)
        .position(|row| mired < row[0])
        .map_or(ROBERTSON_ISOTHERMS.len() - 1, |p| p + 1);

    let [m0, u0, v0, s0] = ROBERTSON_ISOTHERMS[idx - 1];
    let [m1, u1, v1, s1] = ROBERTSON_ISOTHERMS[idx];
    let f = (m1 - mired) / (m1 - m0).max(1e-9);

    let norm_dir = |slope: f64| -> (f64, f64) {
        let len = (1.0 + slope * slope).sqrt();
        (1.0 / len, slope / len)
    };
    let d0 = norm_dir(s0);
    let d1 = norm_dir(s1);
    let du = d0.0 * f + d1.0 * (1.0 - f);
    let dv = d0.1 * f + d1.1 * (1.0 - f);
    let dlen = (du * du + dv * dv).sqrt().max(1e-9);

    // Positive tint shifts toward magenta (negative Duv along isotherm)
    let duv = tint / -3000.0;
    let u = u0 * f + u1 * (1.0 - f) + (du / dlen) * duv;
    let v = v0 * f + v1 * (1.0 - f) + (dv / dlen) * duv;
    let denom = (u - 4.0 * v + 2.0).max(1e-9);
    (1.5 * u / denom, v / denom)
}

fn xy_to_bradford_lms(x: f64, y: f64) -> [f64; 3] {
    let xyz = [x / y, 1.0, (1.0 - x - y) / y];
    [
        0.8951 * xyz[0] + 0.2664 * xyz[1] - 0.1614 * xyz[2],
        -0.7502 * xyz[0] + 1.7135 * xyz[1] + 0.0367 * xyz[2],
        0.0389 * xyz[0] - 0.0685 * xyz[1] + 1.0296 * xyz[2],
    ]
}

/// Compute physically-grounded Bradford chromatic adaptation RGB gains in linear sRGB
/// for a target `(temperature_slider, tint_slider)` relative to `DEFAULT_REFERENCE_KELVIN`.
pub fn kelvin_tint_to_wb_gains(temp_slider: f32, tint_slider: f32) -> (f32, f32, f32) {
    if temp_slider.abs() < 1e-4 && tint_slider.abs() < 1e-4 {
        return (1.0, 1.0, 1.0);
    }
    let ref_k = DEFAULT_REFERENCE_KELVIN as f64;
    let adj_k = temperature_slider_to_kelvin(temp_slider) as f64;
    let adj_tint = (tint_slider as f64) * 1.5;

    let (rx, ry) = kelvin_tint_to_xy(ref_k, 0.0);
    let (tx, ty) = kelvin_tint_to_xy(adj_k, adj_tint);
    let lms_ref = xy_to_bradford_lms(rx, ry);
    let lms_tgt = xy_to_bradford_lms(tx, ty);

    // Chromatic adaptation ratio: when target K > ref K (warmer scene illuminant),
    // dividing by cooler source cone response boosts red and reduces blue naturally.
    let s0 = (lms_ref[0] / lms_tgt[0].max(1e-6)).clamp(0.2, 5.0);
    let s1 = (lms_ref[1] / lms_tgt[1].max(1e-6)).clamp(0.2, 5.0);
    let s2 = (lms_ref[2] / lms_tgt[2].max(1e-6)).clamp(0.2, 5.0);

    // Project Bradford diagonal adaptation onto sRGB primaries via XYZ -> sRGB white point
    // (diagonal approximation in linear sRGB keeps pipeline fast & invertible while matching locus)
    const SRGB_TO_XYZ: [[f64; 3]; 3] = [
        [0.4124564, 0.3575761, 0.1804375],
        [0.2126729, 0.7151522, 0.0721750],
        [0.0193339, 0.1191920, 0.9503041],
    ];
    const XYZ_TO_SRGB: [[f64; 3]; 3] = [
        [3.2404542, -1.5371385, -0.4985314],
        [-0.9692660, 1.8760108, 0.0415560],
        [0.0556434, -0.2040259, 1.0572252],
    ];
    const BRADFORD: [[f64; 3]; 3] = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    const BRADFORD_INV: [[f64; 3]; 3] = [
        [0.9869929, -0.1470543, 0.1599627],
        [0.4323053, 0.5183603, 0.0492912],
        [-0.0085287, 0.0400428, 0.9684867],
    ];
    let mul_mv = |m: &[[f64; 3]; 3], v: [f64; 3]| -> [f64; 3] {
        [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
        ]
    };
    let white_xyz = mul_mv(&SRGB_TO_XYZ, [1.0, 1.0, 1.0]);
    let white_lms = mul_mv(&BRADFORD, white_xyz);
    let adapted_lms = [white_lms[0] * s0, white_lms[1] * s1, white_lms[2] * s2];
    let adapted_xyz = mul_mv(&BRADFORD_INV, adapted_lms);
    let adapted_rgb = mul_mv(&XYZ_TO_SRGB, adapted_xyz);

    let wr = adapted_rgb[0].clamp(0.2, 4.0) as f32;
    let wg = adapted_rgb[1].clamp(0.2, 4.0) as f32;
    let wb = adapted_rgb[2].clamp(0.2, 4.0) as f32;
    let luma = (0.2126 * wr + 0.7152 * wg + 0.0722 * wb).max(1e-4);
    (wr / luma, wg / luma, wb / luma)
}

#[inline(always)]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Color-preserving highlight reconstruction: fixes magenta clipped highlights (`min(R, B) > G`)
/// and smoothly desaturates extreme clipped sensor channels toward luminance-consistent white.
#[inline(always)]
pub fn recover_highlights_linear(r: f32, g: f32, b: f32, strength: f32) -> (f32, f32, f32) {
    let max_c = r.max(g).max(b);
    if strength <= 1e-4 || max_c <= 0.55 {
        return (r, g, b);
    }
    let mut cr = r;
    let mut cg = g;
    let mut cb = b;
    let blend = smoothstep(0.55, 1.35, max_c) * strength;

    // 1. Repair clipped magenta cast where red & blue exceed green above sensor clip knee
    let rb_min = cr.min(cb);
    let magenta = (rb_min - cg).max(0.0);
    if magenta > 0.0 {
        let target_g = rb_min * 0.80 + ((cr + cb) * 0.5) * 0.20;
        let fix = (target_g - cg).max(0.0);
        let mag_w = smoothstep(0.0, 0.25, magenta / max_c);
        cg += fix * blend * mag_w;
    }

    // 2. Smooth highlight desaturation rolloff for partially clipped speculars
    let new_max = cr.max(cg).max(cb);
    let min_c = cr.min(cg).min(cb);
    let knee = smoothstep(0.70, 1.85, new_max) * strength;
    if knee > 0.0 {
        let neutrality = (min_c / new_max.max(1e-5)).clamp(0.0, 1.0);
        let core_burn = smoothstep(0.90, 2.8, new_max);
        let desat = (knee * (neutrality * 0.70 + core_burn * 0.30)).clamp(0.0, 1.0);
        let luma = (0.2126 * cr + 0.7152 * cg + 0.0722 * cb).max(min_c);
        let target = luma.max(new_max * 0.85);
        cr = cr * (1.0 - desat) + target * desat;
        cg = cg * (1.0 - desat) + target * desat;
        cb = cb * (1.0 - desat) + target * desat;
    }

    (cr, cg, cb)
}

/// Filmic AgX display transform (Troy Sobotka's AgX inset -> log2 -> 6th-order sigmoid -> outset),
/// returning linear light in `[0.0, 1.0]` ready for display sRGB encoding.
#[inline(always)]
pub fn agx_tonemap_linear(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let r = r.max(0.0);
    let g = g.max(0.0);
    let b = b.max(0.0);

    // AgX inset matrix (sRGB linear -> rotated AgX working primaries)
    let ir = 0.842479062253094 * r + 0.0784335999999992 * g + 0.0792237451477643 * b;
    let ig = 0.0423282422610123 * r + 0.878468636469772 * g + 0.0791661274605434 * b;
    let ib = 0.0423756549057051 * r + 0.0784336 * g + 0.879142973793104 * b;

    const MIN_EV: f32 = -12.47393;
    const MAX_EV: f32 = 4.026069;
    const INV_RANGE: f32 = 1.0 / (MAX_EV - MIN_EV);

    let log_norm = |v: f32| -> f32 {
        let ev = v.max(1e-10).log2().clamp(MIN_EV, MAX_EV);
        (ev - MIN_EV) * INV_RANGE
    };

    // Default AgX 6th-order contrast curve approximation
    let contrast = |x: f32| -> f32 {
        let x2 = x * x;
        let x4 = x2 * x2;
        (15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2
            + 0.1191 * x
            - 0.00232)
            .clamp(0.0, 1.0)
    };

    let cr = contrast(log_norm(ir));
    let cg = contrast(log_norm(ig));
    let cb = contrast(log_norm(ib));

    // AgX outset matrix (returns display-referred ~gamma-2.2 sRGB space)
    let or = (1.19687900512017 * cr - 0.0980208811401368 * cg - 0.0990297440797205 * cb)
        .clamp(0.0, 1.0);
    let og = (-0.0528968517574562 * cr + 1.15190312990417 * cg - 0.0989611768448433 * cb)
        .clamp(0.0, 1.0);
    let ob = (-0.0529716355144438 * cr - 0.0980434501171241 * cg + 1.15107367264116 * cb)
        .clamp(0.0, 1.0);

    // Convert back to linear light via 4096-entry gamma-2.2 LUT (zero per-pixel powf)
    let lut = pow22_lut();
    (eval_unit_lut(lut, or), eval_unit_lut(lut, og), eval_unit_lut(lut, ob))
}

fn pow22_lut() -> &'static [f32; 4097] {
    static LUT: OnceLock<[f32; 4097]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0.0f32; 4097];
        for (i, slot) in t.iter_mut().enumerate() {
            *slot = (i as f32 / 4096.0).powf(2.2);
        }
        t
    })
}

fn pow12_lut() -> &'static [f32; 1025] {
    static LUT: OnceLock<[f32; 1025]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0.0f32; 1025];
        for (i, slot) in t.iter_mut().enumerate() {
            *slot = (i as f32 / 1024.0).powf(1.2);
        }
        t
    })
}

#[inline(always)]
fn eval_unit_lut<const N: usize>(lut: &[f32; N], x: f32) -> f32 {
    let max_idx = N - 1;
    let pos = x.clamp(0.0, 1.0) * (max_idx as f32);
    let i0 = (pos as usize).min(max_idx - 1);
    let f = pos - i0 as f32;
    lut[i0] + (lut[i0 + 1] - lut[i0]) * f
}

#[derive(Clone, Copy)]
pub(crate) struct PrecomputedParams {
    pub(crate) exposure_mult: f32,
    pub(crate) wb_r: f32,
    pub(crate) wb_g: f32,
    pub(crate) wb_b: f32,
    pub(crate) highlight_recovery: f32,
    pub(crate) tone_mapping: ToneMappingMode,
    pub(crate) contrast_factor: f32,
    pub(crate) highlights: f32,
    pub(crate) shadows: f32,
    pub(crate) whites: f32,
    pub(crate) blacks: f32,
    pub(crate) dehaze: f32,
    pub(crate) sat_factor: f32,
    pub(crate) vibrance: f32,
    pub(crate) density: f32,
    pub(crate) black_and_white: bool,
    pub(crate) has_hsl: bool,
    pub(crate) hsl: [HslAdjustment; 8],
    pub(crate) has_split_toning: bool,
    pub(crate) split_sh_rgb: (f32, f32, f32),
    pub(crate) split_sh_sat: f32,
    pub(crate) split_hi_rgb: (f32, f32, f32),
    pub(crate) split_hi_sat: f32,
    pub(crate) split_balance: f32,
    pub(crate) apply_tone: bool,
    pub(crate) apply_color: bool,
    pub(crate) apply_soft_clip: bool,
    pub(crate) has_rgb_curve: bool,
    pub(crate) has_r_curve: bool,
    pub(crate) has_g_curve: bool,
    pub(crate) has_b_curve: bool,
    pub(crate) curve_lut: [u8; 256],
    pub(crate) curve_r_lut: [u8; 256],
    pub(crate) curve_g_lut: [u8; 256],
    pub(crate) curve_b_lut: [u8; 256],
}

impl PrecomputedParams {
    pub(crate) fn from_settings(s: &EditSettings) -> Self {
        let exposure_mult = 2.0f32.powf(s.exposure);
        let (wb_r, wb_g, wb_b) = kelvin_tint_to_wb_gains(s.temperature, s.tint);

        let dehaze = s.dehaze / 100.0;
        let contrast_factor = 1.0 + (s.contrast / 100.0) * 0.85 + dehaze * 0.28;
        let highlights = s.highlights / 100.0;
        let shadows = s.shadows / 100.0;
        let whites = s.whites / 100.0;
        let blacks = s.blacks / 100.0;
        let highlight_recovery = (s.highlight_recovery / 100.0).clamp(0.0, 1.0);
        let sat_factor = 1.0 + (s.saturation / 100.0) + dehaze * 0.18;
        let vibrance = s.vibrance / 100.0;
        let density = s.density / 100.0;

        let curve = |ch| crate::tone_points::effective(s, ch);
        let has_rgb_curve = curve(CurveChannel::Rgb).is_modified();
        let has_r_curve = curve(CurveChannel::Red).is_modified();
        let has_g_curve = curve(CurveChannel::Green).is_modified();
        let has_b_curve = curve(CurveChannel::Blue).is_modified();

        let has_hsl = s.has_hsl();
        let has_split_toning = s.has_split_toning();

        Self {
            exposure_mult,
            wb_r,
            wb_g,
            wb_b,
            highlight_recovery,
            tone_mapping: s.tone_mapping,
            contrast_factor,
            highlights,
            shadows,
            whites,
            blacks,
            dehaze,
            sat_factor,
            vibrance,
            density,
            black_and_white: s.black_and_white,
            has_hsl,
            hsl: s.hsl,
            has_split_toning,
            split_sh_rgb: hue_deg_to_rgb(s.split_shadow_hue),
            split_sh_sat: (s.split_shadow_sat / 100.0).clamp(0.0, 1.0),
            split_hi_rgb: hue_deg_to_rgb(s.split_highlight_hue),
            split_hi_sat: (s.split_highlight_sat / 100.0).clamp(0.0, 1.0),
            split_balance: (s.split_balance / 100.0).clamp(-1.0, 1.0),
            apply_tone: s.contrast != 0.0
                || s.highlights != 0.0
                || s.shadows != 0.0
                || s.whites != 0.0
                || s.blacks != 0.0
                || s.dehaze != 0.0,
            apply_color: s.saturation != 0.0
                || s.vibrance != 0.0
                || s.density != 0.0
                || s.dehaze != 0.0
                || s.black_and_white
                || has_hsl
                || has_split_toning,
            apply_soft_clip: s.has_tonal_or_color_edits(),
            has_rgb_curve,
            has_r_curve,
            has_g_curve,
            has_b_curve,
            curve_lut: build_tone_curve_lut(curve(CurveChannel::Rgb)),
            curve_r_lut: build_tone_curve_lut(curve(CurveChannel::Red)),
            curve_g_lut: build_tone_curve_lut(curve(CurveChannel::Green)),
            curve_b_lut: build_tone_curve_lut(curve(CurveChannel::Blue)),
        }
    }
}

/// Evaluate the 5-point tone curve using Fritsch-Carlson monotonic cubic Hermite interpolation
/// (zero overshoot / ringing, C1-continuous) at normalized input `x` in `0.0..=1.0`.
pub fn eval_tone_curve(points: &[f32; 5], x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    // Slopes across each of the 4 equal-width (h = 0.25) intervals
    let mut d = [0.0f32; 4];
    for i in 0..4 {
        d[i] = (points[i + 1] - points[i]) * 4.0;
    }
    // Initial tangents
    let mut m = [0.0f32; 5];
    m[0] = d[0];
    m[4] = d[3];
    for i in 1..4 {
        if d[i - 1] * d[i] <= 0.0 {
            m[i] = 0.0;
        } else {
            m[i] = 0.5 * (d[i - 1] + d[i]);
        }
    }
    // Fritsch-Carlson monotonicity limiter
    for i in 0..4 {
        if d[i].abs() < 1e-6 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
        } else {
            let alpha = m[i] / d[i];
            let beta = m[i + 1] / d[i];
            let sq = alpha * alpha + beta * beta;
            if sq > 9.0 {
                let tau = 3.0 / sq.sqrt();
                m[i] = tau * alpha * d[i];
                m[i + 1] = tau * beta * d[i];
            }
        }
    }

    let seg_f = (x * 4.0).clamp(0.0, 3.9999);
    let seg = seg_f as usize;
    let t = seg_f - seg as f32;
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;

    let y = h00 * points[seg] + h10 * 0.25 * m[seg] + h01 * points[seg + 1] + h11 * 0.25 * m[seg + 1];
    y.clamp(0.0, 1.0)
}

fn build_tone_curve_lut(curve: crate::tone_points::Curve<'_>) -> [u8; 256] {
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let x = i as f32 / 255.0;
        let y = curve.eval(x);
        *slot = (y * 255.0).round() as u8;
    }
    lut
}

#[inline(always)]
fn hue_deg_to_rgb(deg: f32) -> (f32, f32, f32) {
    let h = ((deg % 360.0) + 360.0) % 360.0 / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    }
}

#[inline(always)]
fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let s = if max > 1e-6 { delta / max } else { 0.0 };
    let h = if delta < 1e-6 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if max == g {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    (h, s, max)
}

#[inline(always)]
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let c = v * s;
    let h60 = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (h60 % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h60 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    (r1 + m, g1 + m, b1 + m)
}

/// Smoothly interpolate 8-channel HSL adjustment at hue angle `h_deg` in `[0, 360)`.
#[inline(always)]
fn sample_hsl_weights(h_deg: f32, hsl: &[HslAdjustment; 8]) -> (f32, f32, f32) {
    // Centers: [0, 30, 60, 120, 180, 240, 280, 320] wrapping to 360 (=0)
    let h = h_deg.rem_euclid(360.0);
    let (i0, i1, t) = if h < 30.0 {
        (0, 1, h / 30.0)
    } else if h < 60.0 {
        (1, 2, (h - 30.0) / 30.0)
    } else if h < 120.0 {
        (2, 3, (h - 60.0) / 60.0)
    } else if h < 180.0 {
        (3, 4, (h - 120.0) / 60.0)
    } else if h < 240.0 {
        (4, 5, (h - 180.0) / 60.0)
    } else if h < 280.0 {
        (5, 6, (h - 240.0) / 40.0)
    } else if h < 320.0 {
        (6, 7, (h - 280.0) / 40.0)
    } else {
        (7, 0, (h - 320.0) / 40.0)
    };
    // Smoothstep blend eliminates any sharp transitions between hue channels
    let w1 = t * t * (3.0 - 2.0 * t);
    let w0 = 1.0 - w1;
    let a = hsl[i0];
    let b = hsl[i1];
    (
        a.hue * w0 + b.hue * w1,
        a.saturation * w0 + b.saturation * w1,
        a.luminance * w0 + b.luminance * w1,
    )
}

/// Linear-space pixel processing WITHOUT final `[0, 1]` clipping so local masks can recover RAW headroom.
#[inline(always)]
fn process_pixel_unclipped(r: f32, g: f32, b: f32, p: &PrecomputedParams) -> (f32, f32, f32) {
    // 1. Exposure & White Balance in linear light
    let mut r = (r * p.exposure_mult * p.wb_r).max(0.0);
    let mut g = (g * p.exposure_mult * p.wb_g).max(0.0);
    let mut b = (b * p.exposure_mult * p.wb_b).max(0.0);

    // 1b. Color-preserving highlight reconstruction (magenta clip fix + smooth desaturation)
    if p.highlight_recovery > 1e-4 {
        let (hr, hg, hb) = recover_highlights_linear(r, g, b, p.highlight_recovery);
        r = hr;
        g = hg;
        b = hb;
    }

    // 2. Tone shaping (Blacks / Shadows / Highlights / Whites / Dehaze / Contrast)
    if p.apply_tone {
        if p.dehaze != 0.0 {
            let offset = p.dehaze * 0.045;
            r = (r - offset).max(0.0);
            g = (g - offset).max(0.0);
            b = (b - offset).max(0.0);
        }

        let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-6);
        let mut target_luma = luma;

        if p.blacks != 0.0 {
            let blk_w = (1.0 - (luma / 0.14).min(1.0)).powi(2);
            target_luma = (target_luma + p.blacks * 0.06 * blk_w).max(1e-6);
        }

        if p.shadows != 0.0 {
            let shadow_w = (1.0 - (luma / 0.35).min(1.0)).powi(2);
            target_luma *= (p.shadows * 1.4 * shadow_w).exp2();
        }

        if p.highlights != 0.0 {
            let hi_t = ((luma - 0.20) / 0.80).clamp(0.0, 1.5);
            let hi_w = hi_t * hi_t / (1.0 + hi_t * hi_t);
            target_luma *= (p.highlights * 1.5 * hi_w).exp2();
        }

        if p.whites != 0.0 {
            let w_t = ((luma - 0.50) / 0.50).clamp(0.0, 1.5);
            target_luma *= (p.whites * 0.9 * w_t * w_t).exp2();
        }

        if (p.contrast_factor - 1.0).abs() > 1e-4 {
            const PIVOT: f32 = 0.18;
            target_luma = PIVOT * (target_luma / PIVOT).max(1e-6).powf(p.contrast_factor);
        }

        let ratio = (target_luma / luma).clamp(0.0, 16.0);
        r *= ratio;
        g *= ratio;
        b *= ratio;
    }

    // 3. Color: 8-channel HSL, Saturation, Vibrance, Density, B&W, Split Toning
    if p.apply_color {
        if p.has_hsl {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            if s > 0.015 {
                let (dh, ds, dl) = sample_hsl_weights(h, &p.hsl);
                let chroma_w = (s * 2.5).clamp(0.0, 1.0);
                let nh = (h + (dh / 100.0) * 35.0).rem_euclid(360.0);
                let ns = (s * (1.0 + (ds / 100.0))).clamp(0.0, 1.0);
                let lum_mult = ((dl / 100.0) * 0.95 * chroma_w).exp2();
                let (hr, hg, hb) = hsv_to_rgb(nh, ns, v * lum_mult);
                r = hr;
                g = hg;
                b = hb;
            }
        }

        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if p.black_and_white {
            r = luma;
            g = luma;
            b = luma;
        } else {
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

            if p.density != 0.0 {
                let dens_mult = (1.0 - p.density * 0.28 * chroma).clamp(0.4, 1.6);
                r *= dens_mult;
                g *= dens_mult;
                b *= dens_mult;
            }
        }

        if p.has_split_toning {
            let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.5);
            let pivot = (0.22 + p.split_balance * 0.16).clamp(0.04, 0.55);
            let hi_w = eval_unit_lut(pow12_lut(), (luma / (pivot * 2.0)).clamp(0.0, 1.0));
            let sh_w = 1.0 - hi_w;
            let sh_amt = p.split_sh_sat * sh_w * 0.35;
            let hi_amt = p.split_hi_sat * hi_w * 0.35;
            if sh_amt > 1e-4 {
                let tr = p.split_sh_rgb.0 * luma;
                let tg = p.split_sh_rgb.1 * luma;
                let tb = p.split_sh_rgb.2 * luma;
                r = r * (1.0 - sh_amt) + tr * sh_amt;
                g = g * (1.0 - sh_amt) + tg * sh_amt;
                b = b * (1.0 - sh_amt) + tb * sh_amt;
            }
            if hi_amt > 1e-4 {
                let tr = p.split_hi_rgb.0 * luma;
                let tg = p.split_hi_rgb.1 * luma;
                let tb = p.split_hi_rgb.2 * luma;
                r = r * (1.0 - hi_amt) + tr * hi_amt;
                g = g * (1.0 - hi_amt) + tg * hi_amt;
                b = b * (1.0 - hi_amt) + tb * hi_amt;
            }
        }
    }

    (r.max(0.0), g.max(0.0), b.max(0.0))
}

#[inline(always)]
fn process_pixel(r: f32, g: f32, b: f32, p: &PrecomputedParams) -> (f32, f32, f32) {
    let (mut r, mut g, mut b) = process_pixel_unclipped(r, g, b, p);
    if p.tone_mapping == ToneMappingMode::AgX {
        let (ar, ag, ab) = agx_tonemap_linear(r, g, b);
        return (ar.clamp(0.0, 1.0), ag.clamp(0.0, 1.0), ab.clamp(0.0, 1.0));
    }
    if p.apply_soft_clip && (r > 0.96 || g > 0.96 || b > 0.96) {
        r = soft_clip(r);
        g = soft_clip(g);
        b = soft_clip(b);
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

fn srgb_u16_to_linear_lut() -> &'static [f32; 65536] {
    static LUT: OnceLock<Box<[f32; 65536]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = Box::new([0.0f32; 65536]);
        let inv = 1.0 / 65535.0;
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = srgb_to_linear((i as f32) * inv);
        }
        table
    })
}

fn linear_to_srgb_shadow_lut() -> &'static [u8; 513] {
    static LUT: OnceLock<[u8; 513]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0u8; 513];
        for (i, slot) in table.iter_mut().enumerate() {
            let lin = (i as f32) * (0.02 / 512.0);
            *slot = (linear_to_srgb_exact(lin) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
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

/// Accurate & fast linear -> sRGB8 conversion: high-resolution 512-entry shadow LUT in `< 0.02`
/// (step 0.000039, <0.1 LSB error, zero `powf`) and 4096-entry LUT above `0.02`.
#[inline(always)]
fn linear_to_srgb_u8(linear: f32) -> u8 {
    let c = linear.clamp(0.0, 1.0);
    if c < 0.02 {
        let idx = (c * (512.0 / 0.02) + 0.5) as usize;
        linear_to_srgb_shadow_lut()[idx.min(512)]
    } else {
        let idx = (c * (SRGB_LUT_SIZE as f32) + 0.5) as usize;
        linear_to_srgb_lut()[idx.min(SRGB_LUT_SIZE)]
    }
}

/// Explicit per-field patch state for selective multi-image Develop editing:
/// `Unchanged` preserves each target photo's existing value; `Set(v)` overwrites it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum GlobalFieldPatch<T> {
    #[default]
    Unchanged,
    Set(T),
}

impl<T: Copy> GlobalFieldPatch<T> {
    pub fn is_changed(&self) -> bool {
        matches!(self, Self::Set(_))
    }

    pub fn apply(&self, target: &mut T) {
        if let Self::Set(v) = *self {
            *target = v;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HslChannelPatch {
    pub hue: GlobalFieldPatch<f32>,
    pub saturation: GlobalFieldPatch<f32>,
    pub luminance: GlobalFieldPatch<f32>,
}

impl HslChannelPatch {
    pub fn is_empty(&self) -> bool {
        !self.hue.is_changed() && !self.saturation.is_changed() && !self.luminance.is_changed()
    }

    pub fn diff(before: &HslAdjustment, after: &HslAdjustment) -> Self {
        let mut p = Self::default();
        if (before.hue - after.hue).abs() > 1e-4 {
            p.hue = GlobalFieldPatch::Set(after.hue);
        }
        if (before.saturation - after.saturation).abs() > 1e-4 {
            p.saturation = GlobalFieldPatch::Set(after.saturation);
        }
        if (before.luminance - after.luminance).abs() > 1e-4 {
            p.luminance = GlobalFieldPatch::Set(after.luminance);
        }
        p
    }

    pub fn apply(&self, target: &mut HslAdjustment) {
        self.hue.apply(&mut target.hue);
        self.saturation.apply(&mut target.saturation);
        self.luminance.apply(&mut target.luminance);
    }
}

/// Captures only the Global-layer fields modified during a Develop gesture so applying it
/// across all multi-selected photos updates only touched sliders while preserving each photo's
/// untouched global settings, local mask layers, watermarks, crops, redactions, and versions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DevelopMultiSelectGlobalPatch {
    pub exposure: GlobalFieldPatch<f32>,
    pub contrast: GlobalFieldPatch<f32>,
    pub highlights: GlobalFieldPatch<f32>,
    pub shadows: GlobalFieldPatch<f32>,
    pub whites: GlobalFieldPatch<f32>,
    pub blacks: GlobalFieldPatch<f32>,
    pub highlight_recovery: GlobalFieldPatch<f32>,
    pub tone_mapping: GlobalFieldPatch<ToneMappingMode>,
    pub raw_decode_profile: GlobalFieldPatch<Option<RawDecodeProfile>>,
    pub temperature: GlobalFieldPatch<f32>,
    pub tint: GlobalFieldPatch<f32>,
    pub saturation: GlobalFieldPatch<f32>,
    pub vibrance: GlobalFieldPatch<f32>,
    pub density: GlobalFieldPatch<f32>,
    pub black_and_white: GlobalFieldPatch<bool>,
    pub hsl: [HslChannelPatch; 8],
    pub split_shadow_hue: GlobalFieldPatch<f32>,
    pub split_shadow_sat: GlobalFieldPatch<f32>,
    pub split_highlight_hue: GlobalFieldPatch<f32>,
    pub split_highlight_sat: GlobalFieldPatch<f32>,
    pub split_balance: GlobalFieldPatch<f32>,
    pub sharpness: GlobalFieldPatch<f32>,
    pub clarity: GlobalFieldPatch<f32>,
    pub dehaze: GlobalFieldPatch<f32>,
    pub luma_noise_reduction: GlobalFieldPatch<f32>,
    pub chroma_noise_reduction: GlobalFieldPatch<f32>,
    pub vignette_amount: GlobalFieldPatch<f32>,
    pub vignette_midpoint: GlobalFieldPatch<f32>,
    pub vignette_feather: GlobalFieldPatch<f32>,
    pub grain_amount: GlobalFieldPatch<f32>,
    pub grain_size: GlobalFieldPatch<f32>,
    pub halation: GlobalFieldPatch<f32>,
    pub bloom: GlobalFieldPatch<f32>,
    pub edge_blur: GlobalFieldPatch<f32>,
    pub tone_curve: GlobalFieldPatch<[f32; 5]>,
    pub tone_curve_r: GlobalFieldPatch<[f32; 5]>,
    pub tone_curve_g: GlobalFieldPatch<[f32; 5]>,
    pub tone_curve_b: GlobalFieldPatch<[f32; 5]>,
    pub hdr_enabled: GlobalFieldPatch<bool>,
    pub hdr_headroom_stops: GlobalFieldPatch<f32>,
}

impl DevelopMultiSelectGlobalPatch {
    pub fn diff(before: &EditSettings, after: &EditSettings) -> Self {
        let mut p = Self::default();
        let diff_f32 = |a: f32, b: f32| {
            if (a - b).abs() > 1e-4 {
                GlobalFieldPatch::Set(b)
            } else {
                GlobalFieldPatch::Unchanged
            }
        };
        let diff_curve = |a: [f32; 5], b: [f32; 5]| {
            if a.iter().zip(b.iter()).any(|(x, y)| (x - y).abs() > 1e-4) {
                GlobalFieldPatch::Set(b)
            } else {
                GlobalFieldPatch::Unchanged
            }
        };
        p.exposure = diff_f32(before.exposure, after.exposure);
        p.contrast = diff_f32(before.contrast, after.contrast);
        p.highlights = diff_f32(before.highlights, after.highlights);
        p.shadows = diff_f32(before.shadows, after.shadows);
        p.whites = diff_f32(before.whites, after.whites);
        p.blacks = diff_f32(before.blacks, after.blacks);
        p.highlight_recovery = diff_f32(before.highlight_recovery, after.highlight_recovery);
        if before.tone_mapping != after.tone_mapping {
            p.tone_mapping = GlobalFieldPatch::Set(after.tone_mapping);
        }
        if before.raw_decode_profile != after.raw_decode_profile {
            p.raw_decode_profile = GlobalFieldPatch::Set(after.raw_decode_profile);
        }
        p.temperature = diff_f32(before.temperature, after.temperature);
        p.tint = diff_f32(before.tint, after.tint);
        p.saturation = diff_f32(before.saturation, after.saturation);
        p.vibrance = diff_f32(before.vibrance, after.vibrance);
        p.density = diff_f32(before.density, after.density);
        if before.black_and_white != after.black_and_white {
            p.black_and_white = GlobalFieldPatch::Set(after.black_and_white);
        }
        for i in 0..8 {
            p.hsl[i] = HslChannelPatch::diff(&before.hsl[i], &after.hsl[i]);
        }
        p.split_shadow_hue = diff_f32(before.split_shadow_hue, after.split_shadow_hue);
        p.split_shadow_sat = diff_f32(before.split_shadow_sat, after.split_shadow_sat);
        p.split_highlight_hue = diff_f32(before.split_highlight_hue, after.split_highlight_hue);
        p.split_highlight_sat = diff_f32(before.split_highlight_sat, after.split_highlight_sat);
        p.split_balance = diff_f32(before.split_balance, after.split_balance);
        p.sharpness = diff_f32(before.sharpness, after.sharpness);
        p.clarity = diff_f32(before.clarity, after.clarity);
        p.dehaze = diff_f32(before.dehaze, after.dehaze);
        p.luma_noise_reduction = diff_f32(before.luma_noise_reduction, after.luma_noise_reduction);
        p.chroma_noise_reduction =
            diff_f32(before.chroma_noise_reduction, after.chroma_noise_reduction);
        p.vignette_amount = diff_f32(before.vignette_amount, after.vignette_amount);
        p.vignette_midpoint = diff_f32(before.vignette_midpoint, after.vignette_midpoint);
        p.vignette_feather = diff_f32(before.vignette_feather, after.vignette_feather);
        p.grain_amount = diff_f32(before.grain_amount, after.grain_amount);
        p.grain_size = diff_f32(before.grain_size, after.grain_size);
        p.halation = diff_f32(before.halation, after.halation);
        p.bloom = diff_f32(before.bloom, after.bloom);
        p.edge_blur = diff_f32(before.edge_blur, after.edge_blur);
        p.tone_curve = diff_curve(before.tone_curve, after.tone_curve);
        p.tone_curve_r = diff_curve(before.tone_curve_r, after.tone_curve_r);
        p.tone_curve_g = diff_curve(before.tone_curve_g, after.tone_curve_g);
        p.tone_curve_b = diff_curve(before.tone_curve_b, after.tone_curve_b);
        if before.hdr_enabled != after.hdr_enabled {
            p.hdr_enabled = GlobalFieldPatch::Set(after.hdr_enabled);
        }
        p.hdr_headroom_stops = diff_f32(before.hdr_headroom_stops, after.hdr_headroom_stops);
        p
    }

    pub fn is_empty(&self) -> bool {
        !self.exposure.is_changed()
            && !self.contrast.is_changed()
            && !self.highlights.is_changed()
            && !self.shadows.is_changed()
            && !self.whites.is_changed()
            && !self.blacks.is_changed()
            && !self.highlight_recovery.is_changed()
            && !self.tone_mapping.is_changed()
            && !self.raw_decode_profile.is_changed()
            && !self.temperature.is_changed()
            && !self.tint.is_changed()
            && !self.saturation.is_changed()
            && !self.vibrance.is_changed()
            && !self.density.is_changed()
            && !self.black_and_white.is_changed()
            && self.hsl.iter().all(|h| h.is_empty())
            && !self.split_shadow_hue.is_changed()
            && !self.split_shadow_sat.is_changed()
            && !self.split_highlight_hue.is_changed()
            && !self.split_highlight_sat.is_changed()
            && !self.split_balance.is_changed()
            && !self.sharpness.is_changed()
            && !self.clarity.is_changed()
            && !self.dehaze.is_changed()
            && !self.luma_noise_reduction.is_changed()
            && !self.chroma_noise_reduction.is_changed()
            && !self.vignette_amount.is_changed()
            && !self.vignette_midpoint.is_changed()
            && !self.vignette_feather.is_changed()
            && !self.grain_amount.is_changed()
            && !self.grain_size.is_changed()
            && !self.halation.is_changed()
            && !self.bloom.is_changed()
            && !self.edge_blur.is_changed()
            && !self.tone_curve.is_changed()
            && !self.tone_curve_r.is_changed()
            && !self.tone_curve_g.is_changed()
            && !self.tone_curve_b.is_changed()
            && !self.hdr_enabled.is_changed()
            && !self.hdr_headroom_stops.is_changed()
    }

    pub fn apply_to(&self, target: &mut EditSettings) {
        self.exposure.apply(&mut target.exposure);
        self.contrast.apply(&mut target.contrast);
        self.highlights.apply(&mut target.highlights);
        self.shadows.apply(&mut target.shadows);
        self.whites.apply(&mut target.whites);
        self.blacks.apply(&mut target.blacks);
        self.highlight_recovery.apply(&mut target.highlight_recovery);
        self.tone_mapping.apply(&mut target.tone_mapping);
        self.raw_decode_profile.apply(&mut target.raw_decode_profile);
        self.temperature.apply(&mut target.temperature);
        self.tint.apply(&mut target.tint);
        self.saturation.apply(&mut target.saturation);
        self.vibrance.apply(&mut target.vibrance);
        self.density.apply(&mut target.density);
        self.black_and_white.apply(&mut target.black_and_white);
        for i in 0..8 {
            self.hsl[i].apply(&mut target.hsl[i]);
        }
        self.split_shadow_hue.apply(&mut target.split_shadow_hue);
        self.split_shadow_sat.apply(&mut target.split_shadow_sat);
        self.split_highlight_hue.apply(&mut target.split_highlight_hue);
        self.split_highlight_sat.apply(&mut target.split_highlight_sat);
        self.split_balance.apply(&mut target.split_balance);
        self.sharpness.apply(&mut target.sharpness);
        self.clarity.apply(&mut target.clarity);
        self.dehaze.apply(&mut target.dehaze);
        self.luma_noise_reduction
            .apply(&mut target.luma_noise_reduction);
        self.chroma_noise_reduction
            .apply(&mut target.chroma_noise_reduction);
        self.vignette_amount.apply(&mut target.vignette_amount);
        self.vignette_midpoint.apply(&mut target.vignette_midpoint);
        self.vignette_feather.apply(&mut target.vignette_feather);
        self.grain_amount.apply(&mut target.grain_amount);
        self.grain_size.apply(&mut target.grain_size);
        self.halation.apply(&mut target.halation);
        self.bloom.apply(&mut target.bloom);
        self.edge_blur.apply(&mut target.edge_blur);
        self.tone_curve.apply(&mut target.tone_curve);
        self.tone_curve_r.apply(&mut target.tone_curve_r);
        self.tone_curve_g.apply(&mut target.tone_curve_g);
        self.tone_curve_b.apply(&mut target.tone_curve_b);
        self.hdr_enabled.apply(&mut target.hdr_enabled);
        self.hdr_headroom_stops.apply(&mut target.hdr_headroom_stops);
    }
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
                ..RedactRegion::default()
            },
            RedactRegion {
                x: 0.5,
                y: 0.5,
                w: 0.5,
                h: 0.5,
                style: RedactStyle::Mosaic,
                ..RedactRegion::default()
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

    #[test]
    fn mask_layers_apply_local_exposure_and_masked_anonymizer() {
        let mut rgb = Vec::with_capacity(32 * 32 * 3);
        for y in 0..32 {
            for x in 0..32 {
                // High-contrast checkerboard so mosaic/blur clearly changes pixel contrast
                let v = if (x + y) % 2 == 0 { 160u8 } else { 80u8 };
                rgb.extend_from_slice(&[v, v, v]);
            }
        }
        let lin = LinearImage::from_srgb_rgb8(32, 32, &rgb);

        let mut brush = MaskLayer::new(crate::layer_id::LayerId::legacy(1), MaskKind::Brush, "Brush 1".to_string());
        brush.dabs.push(BrushDab {
            x: 0.25,
            y: 0.25,
            radius: 0.22,
            hardness: 0.8,
            flow: 1.0,
            erase: false,
            stroke: 0,
            density: 1.0,
        });
        brush.exposure = 1.5;

        let mut radial = MaskLayer::new(crate::layer_id::LayerId::legacy(2), MaskKind::Radial, "Radial 1".to_string());
        radial.cx = 0.75;
        radial.cy = 0.75;
        radial.rx = 0.2;
        radial.ry = 0.2;
        radial.anonymizer_enabled = true;
        radial.anon_mosaic = true;
        radial.anon_mosaic_size = 16.0;

        let settings = EditSettings {
            layers: vec![brush, radial],
            ..Default::default()
        };
        let base = lin.render_bgra8(&EditSettings::default());
        let rendered = lin.render_bgra8(&settings);

        // Brush center (8,8) should be noticeably brighter than base
        let brush_px = (8 * 32 + 8) * 4;
        assert!(rendered[brush_px + 2] > base[brush_px + 2] + 40);

        // Unmasked corner (30, 2) should remain unchanged
        let corner_px = (2 * 32 + 30) * 4;
        assert_eq!(rendered[corner_px + 2], base[corner_px + 2]);
    }

    #[test]
    fn mosaic_grid_stays_world_locked_when_brush_mask_expands() {
        let mut rgb = Vec::with_capacity(64 * 64 * 3);
        for y in 0..64 {
            for x in 0..64 {
                rgb.push(((x * 7 + y * 3) % 256) as u8);
                rgb.push(((x * 5 + y * 11) % 256) as u8);
                rgb.push(((x * 13 + y * 2) % 256) as u8);
            }
        }
        let lin = LinearImage::from_srgb_rgb8(64, 64, &rgb);

        let mut layer1 = MaskLayer::new(crate::layer_id::LayerId::legacy(1), MaskKind::Brush, "Brush 1".to_string());
        layer1.anonymizer_enabled = true;
        layer1.anon_blur = false;
        layer1.anon_mosaic = true;
        layer1.anon_mosaic_size = 24.0;
        layer1.dabs.push(BrushDab {
            x: 0.65,
            y: 0.65,
            radius: 0.14,
            hardness: 1.0,
            flow: 1.0,
            erase: false,
            stroke: 0,
            density: 1.0,
        });

        let mut layer2 = layer1.clone();
        // Expand the brush mask far up and left (shifting min_x and min_y)
        layer2.dabs.push(BrushDab {
            x: 0.25,
            y: 0.22,
            radius: 0.12,
            hardness: 1.0,
            flow: 1.0,
            erase: false,
            stroke: 0,
            density: 1.0,
        });

        let out1 = lin.render_bgra8(&EditSettings {
            layers: vec![layer1],
            ..Default::default()
        });
        let out2 = lin.render_bgra8(&EditSettings {
            layers: vec![layer2],
            ..Default::default()
        });

        // Pixels inside the first dab (around 42, 42) must NOT shift when adding a dab to the top-left!
        let check_px = (42 * 64 + 42) * 4;
        assert_eq!(&out1[check_px..check_px + 3], &out2[check_px..check_px + 3]);
    }

    #[test]
    fn hsl_straighten_film_vectorscope_and_versions_work() {
        // Red swatch tests HSL channel targeting
        let red = LinearImage::new(16, 16, [0.7, 0.08, 0.08].repeat(16 * 16));
        let mut s_hsl = EditSettings::default();
        s_hsl.hsl[0].saturation = -90.0; // Desaturate Red channel
        let base_rgb = red.render_rgb8(&EditSettings::default());
        let hsl_rgb = red.render_rgb8(&s_hsl);
        assert!(hsl_rgb[0] - hsl_rgb[1] < (base_rgb[0] - base_rgb[1]) / 2);

        // Straighten preserves dimensions and has zero black corners
        let straight = red.straightened(7.5);
        assert_eq!(straight.width, 16);
        assert_eq!(straight.height, 16);
        assert!(straight.pixels[0] > 0.5);

        // Vignette darkens corners relative to center
        let gray = LinearImage::new(32, 32, [0.3, 0.3, 0.3].repeat(32 * 32));
        let vig = gray.render_rgb8(&EditSettings {
            vignette_amount: -80.0,
            ..Default::default()
        });
        let center = (16 * 32 + 16) * 3;
        assert!(vig[center] > vig[0] + 25);

        // Vectorscope renders valid BGRA buffer
        let src = vec![40u8, 120, 230, 255].repeat(32 * 32);
        let vec_scope = render_scope_bgra8(&src, 32, 32, ScopeMode::Vectorscope, 120, 120);
        assert_eq!(vec_scope.len(), 120 * 120 * 4);

        // Fritsch-Carlson monotonic curve never overshoots flat plateaus
        let flat = [0.0, 0.5, 0.5, 0.5, 1.0];
        for i in 25..=75 {
            let y = eval_tone_curve(&flat, i as f32 / 100.0);
            assert!((y - 0.5).abs() < 1e-3, "overshoot at {i}: {y}");
        }

        // WB Eyedropper neutralizes blue cast
        let (temp, _tint) = compute_wb_from_neutral_rgb(0.20, 0.25, 0.40);
        assert!(temp > 15.0, "blue cast should warm temperature, got {temp}");

        // Named versions snapshot & restore without recursion
        let mut s = EditSettings {
            exposure: 1.2,
            contrast: 25.0,
            ..Default::default()
        };
        let v1 = s.save_named_version("High Key".to_string());
        s.exposure = -1.0;
        s.contrast = -20.0;
        assert!(s.apply_named_version(v1));
        assert!((s.exposure - 1.2).abs() < 1e-3);
        assert_eq!(s.versions.len(), 1);

        // Linear mask tonal pass recovers RAW highlight > 1.0
        let bright_raw = LinearImage::new(16, 16, [2.0, 2.0, 2.0].repeat(16 * 16));
        let mut layer = MaskLayer::new(crate::layer_id::LayerId::legacy(1), MaskKind::Box, "Recover".to_string());
        layer.cx = 0.5;
        layer.cy = 0.5;
        layer.rx = 0.5;
        layer.ry = 0.5;
        layer.exposure = -2.0; // Pulls 2.0 linear down to 0.5 linear (~188 sRGB)
        let recovered = bright_raw.render_rgb8(&EditSettings {
            layers: vec![layer],
            ..Default::default()
        });
        let mid = (8 * 16 + 8) * 3;
        assert!(recovered[mid] < 210 && recovered[mid] > 140, "got {}", recovered[mid]);
    }

    #[test]
    fn hdr_linear_pipeline_headroom_false_color_and_hdr_scopes_work() {
        // Build a 32x16 linear image: left half SDR (0.5), right half HDR (+2.0 stops = 4.0 linear ≈ 812 nits)
        let mut pixels = vec![0.0f32; 32 * 16 * 3];
        for y in 0..16 {
            for x in 0..32 {
                let o = (y * 32 + x) * 3;
                let v = if x < 16 { 0.5 } else { 4.0 };
                pixels[o] = v;
                pixels[o + 1] = v;
                pixels[o + 2] = v;
            }
        }
        let img = LinearImage::new(32, 16, pixels);

        let mut hdr_settings = EditSettings::default();
        hdr_settings.hdr_enabled = true;
        hdr_settings.hdr_headroom_stops = 3.0; // Peak 8.0 linear (~1624 nits)

        // 1. Linear output preserves full float32 HDR headroom (> 1.0) without clipping at 1.0
        let (w, h, preview_bgra, edited_lin) =
            img.render_with_linear_output(&hdr_settings, None, false, true, false);
        assert_eq!((w, h), (32, 16));
        assert_eq!(preview_bgra.len(), 32 * 16 * 4);
        let right_o = (8 * 32 + 24) * 3;
        assert!(
            edited_lin.pixels[right_o] > 3.5,
            "HDR linear headroom must stay > 3.5, got {}",
            edited_lin.pixels[right_o]
        );

        // 2. HDR telemetry computes accurate stops, nits, and % HDR
        let stats = HdrStats::from_linear(&edited_lin);
        assert!((stats.peak_stops - 2.0).abs() < 0.1, "peak_stops={}", stats.peak_stops);
        assert!((stats.peak_nits - 812.0).abs() < 20.0, "peak_nits={}", stats.peak_nits);
        assert!(stats.hdr_pixel_pct > 45.0 && stats.hdr_pixel_pct < 55.0);

        // 3. Visualize HDR headroom false-color maps +2.0 EV (4.0 linear) to Gold (251, 191, 36)
        let (_, _, map_bgra, _) =
            img.render_with_linear_output(&hdr_settings, None, false, true, true);
        let px_hdr = (8 * 32 + 24) * 4;
        assert_eq!(
            (map_bgra[px_hdr + 2], map_bgra[px_hdr + 1], map_bgra[px_hdr]),
            (251, 191, 36)
        );

        // 4. SMPTE ST 2084 PQ curve landmarks
        assert!((nits_to_pq(203.0) - 0.581).abs() < 0.01);
        assert!((nits_to_pq(1000.0) - 0.752).abs() < 0.01);
        assert!((nits_to_pq(10_000.0) - 1.0).abs() < 1e-4);

        // 5. HDR scopes render cleanly across all modes & scales, with HDR energy plotted in upper band
        for mode in [
            ScopeMode::Waveform,
            ScopeMode::Parade,
            ScopeMode::Vectorscope,
            ScopeMode::Histogram,
        ] {
            for scale in ScopeScale::ALL {
                let sc = render_hdr_scope_bgra8(&edited_lin, mode, scale, 3.0, 120, 80);
                assert_eq!(sc.len(), 120 * 80 * 4);
            }
        }
        // In +Stops Waveform, right half (4.0 linear = +2 stops -> norm ≈ 0.775 -> y ≈ 18) must be bright
        let wf = render_hdr_scope_bgra8(&edited_lin, ScopeMode::Waveform, ScopeScale::HdrStops, 3.0, 120, 80);
        let hdr_sample_o = (18 * 120 + 90) * 4;
        assert!(
            wf[hdr_sample_o + 1] > 120 || wf[hdr_sample_o + 2] > 120,
            "expected luminous HDR trace in upper +Stops zone"
        );
    }

    #[test]
    fn selective_paste_preserves_existing_redactions() {
        let existing_redaction = RedactRegion {
            x: 0.2,
            y: 0.2,
            w: 0.15,
            h: 0.15,
            style: RedactStyle::Blur,
            ..RedactRegion::default()
        };
        let mut target = EditSettings {
            redactions: vec![existing_redaction],
            ..EditSettings::default()
        };
        let source = EditSettings {
            exposure: 0.5,
            redactions: Vec::new(),
            ..EditSettings::default()
        };
        let mask = SelectiveEditMask {
            tone: true,
            layers: true,
            ..SelectiveEditMask::default()
        };

        target.apply_selective(&source, mask);
        assert!((target.exposure - 0.5).abs() < 1e-4);
        assert_eq!(
            target.redactions.len(),
            1,
            "pasting edits without redactions must never remove existing privacy redactions"
        );
        assert_eq!(target.redactions[0], existing_redaction);
    }

    #[test]
    fn face_aware_auto_draft_prioritizes_prominent_face_and_respects_redactions() {
        // Dark portrait frame with a bright overhead stage light (top strip) and a prominent
        // underexposed portrait face in the center (12% of image area)
        let w = 64usize;
        let h = 64usize;
        let mut pixels = vec![0.03f32; w * h * 3];
        // Bright background spotlight strip (top 4 rows -> ~6% of pixels > 0.95)
        for y in 0..4 {
            for x in 0..w {
                let o = (y * w + x) * 3;
                pixels[o] = 0.98;
                pixels[o + 1] = 0.98;
                pixels[o + 2] = 0.98;
            }
        }
        // Prominent face box: x=0.30..0.65, y=0.30..0.65 (~12.25% area), slightly green-cast dark skin
        for y in 19..42 {
            for x in 19..42 {
                let o = (y * w + x) * 3;
                pixels[o] = 0.085;
                pixels[o + 1] = 0.088; // greenish arena cast
                pixels[o + 2] = 0.052;
            }
        }
        let lin = LinearImage::new(w as u32, h as u32, pixels);

        let no_face = lin.compute_auto_draft(EditSettings::default(), &[]);
        let with_face = lin.compute_auto_draft(
            EditSettings::default(),
            &[(0.30, 0.30, 0.35, 0.35)],
        );
        assert!(with_face.primary_face_area_fraction > 0.10);
        assert!(
            with_face.settings.exposure > no_face.settings.exposure + 0.15,
            "prominent face should lift exposure past background spotlight: face={} vs global={}",
            with_face.settings.exposure,
            no_face.settings.exposure
        );
        assert!(
            with_face.settings.tint > 0.0,
            "greenish skin cast should nudge Tint positive (magenta), got {}",
            with_face.settings.tint
        );

        // Privacy check: when active redaction exists, face sampling must be skipped
        let redacted_base = EditSettings {
            redactions: vec![RedactRegion {
                x: 0.30,
                y: 0.30,
                w: 0.35,
                h: 0.35,
                style: RedactStyle::Mosaic,
                ..RedactRegion::default()
            }],
            ..EditSettings::default()
        };
        let redacted_draft = lin.compute_auto_draft(redacted_base, &[(0.30, 0.30, 0.35, 0.35)]);
        assert_eq!(redacted_draft.primary_face_area_fraction, 0.0);
    }

    #[test]
    fn anonymizer_extended_params_roundtrip_and_render() {
        let reg = RedactRegion {
            x: 0.1,
            y: 0.1,
            w: 0.5,
            h: 0.5,
            style: RedactStyle::Mosaic,
            strength: 0.01, // below floor -> clamped to 0.15
            mosaic_shape: MosaicShape::Hexagon,
            blur_after_mosaic: true,
            desaturate: true,
            color_noise: 0.4,
            seed: 77,
        };
        let s = RedactRegion::serialize_list(&[reg]);
        let parsed = RedactRegion::parse_list(&s);
        assert_eq!(parsed.len(), 1);
        assert!((parsed[0].strength - 0.15).abs() < 1e-3);
        assert_eq!(parsed[0].mosaic_shape, MosaicShape::Hexagon);
        assert!(parsed[0].blur_after_mosaic);
        assert!(parsed[0].desaturate);
        assert!((parsed[0].color_noise - 0.4).abs() < 1e-2);
        assert_eq!(parsed[0].seed, 77);

        // Legacy 4-float XMP format still parses cleanly with defaults
        let legacy = RedactRegion::parse_list("mosaic:0.2000,0.2000,0.3000,0.3000");
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].mosaic_shape, MosaicShape::Square);
        assert!((legacy[0].strength - 0.75).abs() < 1e-3);
    }

    #[test]
    fn kelvin_wb_highlight_recovery_agx_and_classic_nr_work() {
        // 1. Real Kelvin WB: identity at 0, warmer >5500K boosts red/reduces blue, cooler <5500K boosts blue
        assert!((temperature_slider_to_kelvin(0.0) - 5500.0).abs() < 1.0);
        assert!(temperature_slider_to_kelvin(40.0) > 7500.0);
        assert!(temperature_slider_to_kelvin(-40.0) < 4200.0);
        assert_eq!(kelvin_tint_to_wb_gains(0.0, 0.0), (1.0, 1.0, 1.0));
        let (wr, _wg, wb) = kelvin_tint_to_wb_gains(40.0, 0.0);
        assert!(wr > wb, "warm shift should boost red over blue: {wr} vs {wb}");
        let (cr, _cg, cb) = kelvin_tint_to_wb_gains(-40.0, 0.0);
        assert!(cb > cr, "cool shift should boost blue over red: {cb} vs {cr}");

        // 2. Highlight recovery repairs magenta clipped channel (R=1.4, G=0.7, B=1.35)
        let (rr, rg, rb) = recover_highlights_linear(1.4, 0.7, 1.35, 1.0);
        assert!(
            rg > 1.0 && (rr.min(rb) - rg) < 0.2,
            "magenta clip should lift green toward neutral: ({rr}, {rg}, {rb})"
        );

        // 3. AgX compresses super-white linear values smoothly into [0, 1] while desaturating extremes
        let (ar, ag, ab) = agx_tonemap_linear(6.0, 1.2, 0.3);
        assert!((0.0..=1.0).contains(&ar) && (0.0..=1.0).contains(&ag) && (0.0..=1.0).contains(&ab));
        assert!(ag > 0.3 && ab > 0.1, "AgX should smoothly desaturate extreme red highlights");

        // 4. Classic Luma + Chroma NR smooths checkerboard noise while preserving a sharp step edge
        let (w, h) = (32usize, 32usize);
        let mut pixels = vec![0.0f32; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let base = if x < 16 { 0.18f32 } else { 0.65f32 };
                let jitter = if (x + y) % 2 == 0 { 0.04 } else { -0.04 };
                let chroma_jitter = if (x + y) % 2 == 0 { 0.06 } else { -0.06 };
                let o = (y * w + x) * 3;
                pixels[o] = (base + jitter + chroma_jitter).clamp(0.0, 1.0);
                pixels[o + 1] = (base + jitter).clamp(0.0, 1.0);
                pixels[o + 2] = (base + jitter - chroma_jitter).clamp(0.0, 1.0);
            }
        }
        let img = LinearImage {
            width: w as u32,
            height: h as u32,
            pixels,
        };
        let raw_bgra = img.render_bgra8(&EditSettings::default());
        let nr_settings = EditSettings {
            luma_noise_reduction: 80.0,
            chroma_noise_reduction: 90.0,
            ..EditSettings::default()
        };
        let nr_bgra = img.render_bgra8(&nr_settings);

        // Measure chroma & luma variance on the left flat patch (x=4..12, y=4..28)
        let patch_diffs = |buf: &[u8]| -> (f32, f32) {
            let mut luma_diff = 0.0f32;
            let mut chroma_diff = 0.0f32;
            let mut n = 0.0f32;
            for y in 4..28 {
                for x in 4..11 {
                    let a = (y * w + x) * 4;
                    let b = (y * w + x + 1) * 4;
                    luma_diff += (buf[a + 1] as f32 - buf[b + 1] as f32).abs();
                    chroma_diff += ((buf[a + 2] as f32 - buf[a] as f32)
                        - (buf[b + 2] as f32 - buf[b] as f32))
                        .abs();
                    n += 1.0;
                }
            }
            (luma_diff / n, chroma_diff / n)
        };
        let (raw_l, raw_c) = patch_diffs(&raw_bgra);
        let (nr_l, nr_c) = patch_diffs(&nr_bgra);
        assert!(nr_l < raw_l * 0.6, "Luma NR should smooth grain: {nr_l} vs {raw_l}");
        assert!(nr_c < raw_c * 0.35, "Chroma NR should clean color noise: {nr_c} vs {raw_c}");

        // Sharp step edge at x=15 -> x=16 must remain well-defined
        let edge_left = nr_bgra[(16 * w + 14) * 4 + 1] as i32;
        let edge_right = nr_bgra[(16 * w + 17) * 4 + 1] as i32;
        assert!(
            edge_right - edge_left > 60,
            "Luma NR should preserve sharp edge contrast: {edge_left} vs {edge_right}"
        );
    }

    #[test]
    fn cie_1931_scope_gamut_soft_proof_edge_blur_and_rounded_box_mask_work() {
        // 1. CIE 1931 chromaticity scope renders valid BGRA buffer for both linear & 8-bit inputs
        let lin = LinearImage::new(
            16,
            16,
            vec![0.8, 0.1, 0.1, 0.1, 0.8, 0.1, 0.1, 0.1, 0.8, 1.5, 0.2, 0.05]
                .into_iter()
                .cycle()
                .take(16 * 16 * 3)
                .collect(),
        );
        let cie_hdr = render_hdr_scope_bgra8(&lin, ScopeMode::Chromaticity, ScopeScale::Sdr, 2.0, 128, 128);
        assert_eq!(cie_hdr.len(), 128 * 128 * 4);
        assert!(cie_hdr.iter().any(|&b| b > 100), "CIE scope must render chromaticity traces & triangles");

        let bgra_src = lin.render_bgra8(&EditSettings::default());
        let cie_sdr = render_scope_bgra8(&bgra_src, 16, 16, ScopeMode::Chromaticity, 128, 128);
        assert_eq!(cie_sdr.len(), 128 * 128 * 4);

        // 2. Gamut soft-proof detects out-of-gamut HDR/wide-gamut pixels for sRGB
        let mut proof_bgra = bgra_src.clone();
        let oob_srgb = apply_gamut_soft_proof_bgra(&mut proof_bgra, &lin.pixels, GamutProofTarget::Srgb);
        assert!(
            oob_srgb > 20.0,
            "sRGB gamut proof must flag >1.0 linear pixels, got {oob_srgb}%"
        );
        let mut proof_off = bgra_src.clone();
        let oob_off = apply_gamut_soft_proof_bgra(&mut proof_off, &lin.pixels, GamutProofTarget::Off);
        assert_eq!(oob_off, 0.0);
        assert_eq!(proof_off, bgra_src);

        // 3. Rounded Box mask corner_radius softens corners while keeping center at 1.0
        let mut box_sharp = MaskLayer::default();
        box_sharp.kind = MaskKind::Box;
        box_sharp.cx = 0.5;
        box_sharp.cy = 0.5;
        box_sharp.rx = 0.4;
        box_sharp.ry = 0.4;
        box_sharp.feather = 0.02;
        box_sharp.corner_radius = 0.0;
        let m_sharp = box_sharp.rasterize_mask(100, 100);

        let mut box_round = box_sharp.clone();
        box_round.corner_radius = 0.9;
        let m_round = box_round.rasterize_mask(100, 100);

        // Center pixel stays 1.0 in both
        assert!(m_sharp[50 * 100 + 50] > 0.99);
        assert!(m_round[50 * 100 + 50] > 0.99);
        // Near top-left corner of the box (x=13, y=13 -> dx=0.91, dy=0.91) is inside sharp box but outside rounded box!
        assert!(m_sharp[13 * 100 + 13] > 0.8);
        assert!(m_round[13 * 100 + 13] < 0.05);

        // 4. Edge blur keeps center crisp while softening outer corners, and FilmLookPreset applies cleanly
        let mut checker = vec![0.0f32; 64 * 64 * 3];
        for y in 0..64 {
            for x in 0..64 {
                let v = if (x + y) % 2 == 0 { 0.9 } else { 0.05 };
                let o = (y * 64 + x) * 3;
                checker[o] = v;
                checker[o + 1] = v;
                checker[o + 2] = v;
            }
        }
        let chk = LinearImage::new(64, 64, checker);
        let mut s = EditSettings::default();
        FilmLookPreset::Cinestill800T.apply(&mut s);
        assert!(s.halation > 30.0 && s.tone_mapping == ToneMappingMode::AgX);
        let mut eb = EditSettings::default();
        eb.edge_blur = 100.0;
        let eb_out = chk.render_bgra8(&eb);
        let center_diff = (eb_out[(32 * 64 + 32) * 4] as i32 - eb_out[(32 * 64 + 33) * 4] as i32).abs();
        let corner_diff = (eb_out[(2 * 64 + 2) * 4] as i32 - eb_out[(2 * 64 + 3) * 4] as i32).abs();
        assert!(
            center_diff > corner_diff + 40,
            "edge blur should keep center sharp ({center_diff}) while softening corner ({corner_diff})"
        );
    }

    #[test]
    fn cube_3d_lut_global_layer_and_watermark_layers_work() {
        // 1. Parse a 2x2x2 channel-swap 3D .cube LUT (maps R->G, G->B, B->R)
        let cube_text = r#"
            # Test 3D LUT
            TITLE "Channel Swap"
            LUT_3D_SIZE 2
            DOMAIN_MIN 0.0 0.0 0.0
            DOMAIN_MAX 1.0 1.0 1.0
            0.0 0.0 0.0
            0.0 1.0 0.0
            0.0 0.0 1.0
            0.0 1.0 1.0
            1.0 0.0 0.0
            1.0 1.0 0.0
            1.0 0.0 1.0
            1.0 1.0 1.0
        "#;
        let lut = CubeLut::parse_str(cube_text).unwrap();
        assert_eq!(lut.title, "Channel Swap");
        assert!(lut.is_3d && lut.size == 2);
        let (r, g, b) = lut.sample_rgb(1.0, 0.0, 0.0);
        assert!(r < 0.01 && g > 0.99 && b < 0.01, "expected red->green swap, got ({r},{g},{b})");

        // Write .cube to disk and apply via MaskKind::Lut layer
        let tmp = std::env::temp_dir().join(format!(
            "apa_cube_lut_{}.cube",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&tmp, cube_text).unwrap();

        let img = LinearImage::new(
            64,
            64,
            vec![0.8, 0.05, 0.05]
                .into_iter()
                .cycle()
                .take(64 * 64 * 3)
                .collect(),
        );
        let mut lut_layer = MaskLayer::new(crate::layer_id::LayerId::legacy(1), MaskKind::Lut, "Swap LUT".to_string());
        lut_layer.lut_path = Some(tmp.to_string_lossy().to_string());
        lut_layer.opacity = 1.0;

        let mut global_layer = MaskLayer::new(crate::layer_id::LayerId::legacy(2), MaskKind::Global, "Extra Global".to_string());
        global_layer.exposure = 0.5;
        let gm = global_layer.rasterize_mask(8, 8);
        assert!(gm.iter().all(|&v| (v - 1.0).abs() < 1e-4));

        let wm = WatermarkLayer {
            id: crate::layer_id::LayerId::legacy(1),
            name: "Proof".to_string(),
            enabled: true,
            text: "TEST".to_string(),
            image_path: None,
            position: WatermarkLayerPos::Center,
            opacity: 0.9,
            scale: 0.25,
            library: None,
        };

        let mut s = EditSettings::default();
        s.layers.push(lut_layer);
        s.watermarks.push(wm);
        let rendered = img.render_bgra8(&s);
        // Corner pixel (no watermark) should now be green-dominant from the 3D LUT!
        let corner_b = rendered[0];
        let corner_g = rendered[1];
        let corner_r = rendered[2];
        assert!(
            corner_g > corner_r + 80 && corner_g > corner_b + 80,
            "3D LUT should swap red->green, got BGRA ({corner_b},{corner_g},{corner_r})"
        );
        // Center region should contain bright white watermark pixels
        let max_center_r = (20..44)
            .flat_map(|y| (20..44).map(move |x| (x, y)))
            .map(|(x, y)| rendered[(y * 64 + x) * 4 + 2])
            .max()
            .unwrap_or(0);
        assert!(max_center_r > 200, "watermark layer should render bright text in center");

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn fast_box_blur_and_bilateral_nr_preserve_constants_and_smooth_noise() {
        // Constant buffer must remain bit-exact after multi-pass separable box blur
        let (w, h) = (96usize, 80usize);
        let mut const_bgra = vec![0u8; w * h * 4];
        for px in const_bgra.as_chunks_mut::<4>().0 {
            *px = [37, 149, 213, 255];
        }
        fast_box_blur_bgra(&mut const_bgra, w, h, 7, 2);
        for px in const_bgra.as_chunks::<4>().0 {
            assert_eq!(*px, [37, 149, 213, 255]);
        }

        // Bilateral luma NR should reduce checkerboard grain on a flat half while keeping a step edge sharp
        let mut noisy = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let base: i32 = if x < w / 2 { 60 } else { 210 };
                let grain: i32 = if (x + y) % 2 == 0 { 8 } else { -8 };
                let v = (base + grain).clamp(0, 255) as u8;
                let o = (y * w + x) * 4;
                noisy[o] = v;
                noisy[o + 1] = v;
                noisy[o + 2] = v;
                noisy[o + 3] = 255;
            }
        }
        apply_luma_noise_reduction_bgra(&mut noisy, w, h, 85.0);
        // Interior flat region variance must shrink dramatically
        let left_a = noisy[(40 * w + 20) * 4] as i32;
        let left_b = noisy[(40 * w + 21) * 4] as i32;
        assert!(
            (left_a - left_b).abs() <= 4,
            "bilateral NR should smooth flat grain (got {left_a} vs {left_b})"
        );
        // Step edge contrast across x = w/2 must stay crisp
        let edge_left = noisy[(40 * w + (w / 2 - 2)) * 4] as i32;
        let edge_right = noisy[(40 * w + (w / 2 + 2)) * 4] as i32;
        assert!(
            edge_right - edge_left > 120,
            "bilateral NR must preserve strong edges (got {edge_left} vs {edge_right})"
        );

        // LinearCurveLut must closely match exact eval_tone_curve
        let curve = [0.02, 0.20, 0.58, 0.84, 0.98];
        let lut = LinearCurveLut::build_composed(Some(crate::tone_points::Curve::Five(&curve)), None);
        for step in 0..=20 {
            let v = step as f32 * 0.05;
            let expected = srgb_to_linear(eval_tone_curve(&curve, linear_to_srgb_exact(v)));
            let got = lut.eval(v);
            assert!(
                (got - expected).abs() < 5e-4,
                "LinearCurveLut mismatch at {v}: expected {expected}, got {got}"
            );
        }
        // HDR extension > 1.0 scales smoothly by white_end
        let expected_hdr = srgb_to_linear(eval_tone_curve(&curve, 1.0)).max(0.05) * 2.5;
        assert!((lut.eval(2.5) - expected_hdr).abs() < 1e-4);
    }

    #[test]
    fn muted_develop_sections_only_bypass_muted_groups() {
        let mut s = EditSettings::default();
        s.exposure = 1.25;
        s.temperature = 18.0;
        s.saturation = 22.0;
        s.sharpness = 45.0;
        s.vignette_amount = -30.0;
        s.tone_curve = [0.0, 0.2, 0.55, 0.85, 1.0];

        let mut muted = std::collections::HashSet::new();
        muted.insert(DevelopSection::Color);
        muted.insert(DevelopSection::Film);
        let eff = s.with_muted_sections(&muted);

        assert_eq!(eff.temperature, 0.0);
        assert_eq!(eff.saturation, 0.0);
        assert_eq!(eff.vignette_amount, 0.0);
        // Unmuted sections stay untouched
        assert!((eff.exposure - 1.25).abs() < 1e-5);
        assert!((eff.sharpness - 45.0).abs() < 1e-5);
        assert_eq!(eff.tone_curve, s.tone_curve);
    }

    #[test]
    fn analysis_scope_defaults_expanded_and_reorders_cleanly() {
        assert_eq!(ScopeMode::decode_analysis_expanded("").len(), 4);
        assert!(ScopeMode::decode_analysis_expanded("none").is_empty());
        let partial = ScopeMode::decode_analysis_expanded("waveform,chromaticity");
        assert_eq!(partial, vec![ScopeMode::Waveform, ScopeMode::Chromaticity]);

        let reordered = ScopeMode::reordered(
            &ScopeMode::DEVELOP_DEFAULT_ORDER,
            ScopeMode::Chromaticity,
            ScopeMode::Waveform,
        );
        assert_eq!(reordered[0], ScopeMode::Chromaticity);
        assert_eq!(reordered[1], ScopeMode::Waveform);
    }

    #[test]
    fn linked_masks_luminance_range_versions_and_redaction_safe_holds() {
        // 1. Linked mask shares source geometry, applies own invert, and materializes on source delete
        let mut s = EditSettings::default();
        let mut src = MaskLayer::new(crate::layer_id::LayerId::legacy(1), MaskKind::Radial, "Subject".to_string());
        src.cx = 0.25;
        src.cy = 0.25;
        src.rx = 0.2;
        src.ry = 0.2;
        src.feather = 0.05;

        let mut linked = MaskLayer::new(crate::layer_id::LayerId::legacy(2), MaskKind::Brush, "Background".to_string());
        linked.linked_mask_id = Some(crate::layer_id::LayerId::legacy(1));
        linked.inverted = true;
        linked.anonymizer_enabled = true;
        linked.exposure = 1.5;

        s.layers = vec![src, linked];
        let m_linked = s.layers[1].rasterize_mask_with_context(&s.layers, 40, 40, None, None);
        // Inside source radial (10,10) should be inverted -> ~0; far corner (35,35) -> ~1
        assert!(m_linked[10 * 40 + 10] < 0.1);
        assert!(m_linked[35 * 40 + 35] > 0.9);

        // Hold-D mute keeps crop & materialized anonymizer while clearing exposure
        s.exposure = 2.0;
        s.crop = CropRect { x: 0.1, y: 0.1, w: 0.8, h: 0.8 };
        let muted = s.with_edits_muted_keeping_crop_and_redactions();
        assert_eq!(muted.exposure, 0.0);
        assert!(!muted.crop.is_full());
        assert_eq!(muted.layers.len(), 1);
        assert_eq!(muted.layers[0].linked_mask_id, None);
        assert_eq!(muted.layers[0].kind, MaskKind::Radial);
        assert_eq!(muted.layers[0].exposure, 0.0);

        // Hold-M uncropped before resets crop while still preserving materialized anonymizer
        let before = s.with_only_redactions_uncropped();
        assert!(before.crop.is_full());
        assert_eq!(before.layers.len(), 1);
        assert!(before.has_active_redactions());

        // Deleting source materializes linked layer geometry
        assert!(s.remove_layer_preserving_links(crate::layer_id::LayerId::legacy(1)));
        assert_eq!(s.layers.len(), 1);
        assert_eq!(s.layers[0].linked_mask_id, None);
        assert_eq!(s.layers[0].kind, MaskKind::Radial);
        assert!((s.layers[0].cx - 0.25).abs() < 1e-4);

        // 2. Luminance range gating isolates bright pixels cleanly with spatial feather
        let mut lin = vec![0.0f32; 20 * 20 * 3];
        for y in 0..20 {
            for x in 10..20 {
                let o = (y * 20 + x) * 3;
                lin[o] = 0.85;
                lin[o + 1] = 0.85;
                lin[o + 2] = 0.85;
            }
        }
        let mut lum_layer = MaskLayer::new(crate::layer_id::LayerId::legacy(10), MaskKind::Global, "Highlights".to_string());
        lum_layer.lum_range_min = 0.6;
        lum_layer.lum_range_max = 1.0;
        lum_layer.lum_range_smoothness = 0.05;
        lum_layer.lum_range_feather = 0.1;
        let matte = lum_layer.rasterize_mask_with_context(&[lum_layer.clone()], 20, 20, Some(&lin), None);
        assert!(matte[10 * 20 + 2] < 0.15, "dark side should be excluded");
        assert!(matte[10 * 20 + 18] > 0.85, "bright side should be included");

        // 3. Default version export resolution + promote_version_to_main clears default_version_id
        let mut vedit = EditSettings {
            exposure: 0.5,
            redactions: vec![RedactRegion::default()],
            ..Default::default()
        };
        let mut alt = EditSettings {
            exposure: -1.5,
            black_and_white: true,
            ..Default::default()
        };
        alt.versions.clear();
        let vid = vedit.save_named_version("Mono Wire".to_string());
        vedit.versions[0].settings_json = serde_json::to_string(&alt).unwrap();
        vedit.default_version_id = Some(vid);

        let resolved = vedit.resolve_export_settings();
        assert!(resolved.black_and_white);
        assert!((resolved.exposure - (-1.5)).abs() < 1e-4);
        assert_eq!(resolved.redactions.len(), 1, "Main redactions must survive default version switch");

        assert!(vedit.promote_version_to_main(vid));
        assert!(vedit.black_and_white);
        assert_eq!(vedit.default_version_id, None);
    }

    #[test]
    fn raw_decode_profile_and_multi_select_global_patch_work() {
        assert_eq!(
            RawDecodeProfile::from_stored_str("flat"),
            Some(RawDecodeProfile::Linear)
        );
        assert_eq!(
            RawDecodeProfile::from_stored_str("native"),
            Some(RawDecodeProfile::Camera)
        );
        assert_eq!(
            RawDecodeProfile::from_stored_str("linear"),
            Some(RawDecodeProfile::Linear)
        );
        assert_eq!(
            RawDecodeProfile::from_stored_str("camera"),
            Some(RawDecodeProfile::Camera)
        );

        // Camera profile boosts midtone response relative to neutral Linear
        let mut lin = LinearImage {
            width: 2,
            height: 2,
            pixels: vec![0.25, 0.20, 0.15, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 1.5, 1.5, 1.5],
        };
        let orig = lin.pixels.clone();
        RawDecodeProfile::apply_camera_profile_to_linear(&mut lin);
        assert!(lin.pixels[3] > orig[3], "camera profile lifts midtone brightness");
        assert_eq!(lin.pixels[6], 0.0, "pure black remains zero");
        assert!(lin.pixels[9] >= 1.5, "HDR headroom above 1.0 preserved");

        // Selective multi-select patch updates only touched global fields and preserves target crop/layers/untouched sliders
        let before = EditSettings {
            exposure: 0.25,
            temperature: 10.0,
            ..Default::default()
        };
        let mut after = before.clone();
        after.exposure = 1.1;
        after.hsl[0].saturation = 25.0;
        after.raw_decode_profile = Some(RawDecodeProfile::Linear);

        let patch = DevelopMultiSelectGlobalPatch::diff(&before, &after);
        assert!(!patch.is_empty());

        let mut target = EditSettings {
            exposure: -0.5,
            temperature: -30.0,
            contrast: 18.0,
            crop: CropRect {
                x: 0.1,
                y: 0.1,
                w: 0.8,
                h: 0.8,
            },
            layers: vec![MaskLayer::new(crate::layer_id::LayerId::legacy(1), MaskKind::Radial, "Subject".to_string())],
            ..Default::default()
        };
        target.hsl[0].hue = -12.0;
        target.hsl[3].saturation = 40.0;

        patch.apply_to(&mut target);
        assert!((target.exposure - 1.1).abs() < 1e-4);
        assert!((target.temperature - (-30.0)).abs() < 1e-4, "untouched temperature preserved");
        assert!((target.contrast - 18.0).abs() < 1e-4, "untouched contrast preserved");
        assert!((target.hsl[0].saturation - 25.0).abs() < 1e-4);
        assert!((target.hsl[0].hue - (-12.0)).abs() < 1e-4, "untouched HSL hue preserved");
        assert!((target.hsl[3].saturation - 40.0).abs() < 1e-4, "other HSL channel preserved");
        assert_eq!(target.raw_decode_profile, Some(RawDecodeProfile::Linear));
        assert!((target.crop.x - 0.1).abs() < 1e-4, "target crop preserved");
        assert_eq!(target.layers.len(), 1, "target mask layers preserved");
    }

    #[test]
    fn local_mask_clarity_blackout_hex_mosaic_and_selective_paste_privacy() {
        // Textured 64x64 image with a sharp vertical edge at x=32
        let (w, h) = (64usize, 64usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let v = if x < 32 { 80u8 } else { 180u8 };
                let o = (y * w + x) * 3;
                rgb[o] = v;
                rgb[o + 1] = v;
                rgb[o + 2] = v;
            }
        }
        let lin = LinearImage::from_srgb_rgb8(w as u32, h as u32, &rgb);

        // 1. Local clarity/sharpness modifies masked center without touching unmasked corners
        let base_bgra = lin.render_bgra8(&EditSettings::default());
        let mut detail_layer = MaskLayer::new(crate::layer_id::LayerId::legacy(1), MaskKind::Radial, "Detail".to_string());
        detail_layer.cx = 0.5;
        detail_layer.cy = 0.5;
        detail_layer.rx = 0.25;
        detail_layer.ry = 0.25;
        detail_layer.feather = 0.1;
        detail_layer.clarity = 70.0;
        detail_layer.sharpness = 60.0;
        let detail_settings = EditSettings {
            layers: vec![detail_layer],
            ..Default::default()
        };
        let detail_bgra = lin.render_bgra8(&detail_settings);
        let corner_diff = (detail_bgra[2] as i32 - base_bgra[2] as i32).abs();
        let edge_idx = (32 * w + 32) * 4;
        let center_diff = (detail_bgra[edge_idx + 2] as i32 - base_bgra[edge_idx + 2] as i32).abs();
        assert_eq!(corner_diff, 0, "unmasked corner must remain untouched");
        assert!(center_diff > 5, "masked center edge must show local clarity/sharpness delta");

        // 2. Masked Anonymizer Blackout fills masked center to dark black
        let mut blk_layer = MaskLayer::new(crate::layer_id::LayerId::legacy(2), MaskKind::Radial, "Blackout".to_string());
        blk_layer.cx = 0.5;
        blk_layer.cy = 0.5;
        blk_layer.rx = 0.25;
        blk_layer.ry = 0.25;
        blk_layer.feather = 0.0;
        blk_layer.anonymizer_enabled = true;
        blk_layer.anon_blur = false;
        blk_layer.anon_mosaic = false;
        blk_layer.anon_blackout = true;
        assert!(blk_layer.is_active_anonymizer());
        let blk_settings = EditSettings {
            layers: vec![blk_layer.clone()],
            ..Default::default()
        };
        assert!(blk_settings.has_active_redactions());
        let blk_bgra = lin.render_bgra8(&blk_settings);
        assert!(blk_bgra[edge_idx + 2] <= 18, "blackout must crush center red channel");

        // 3. Hexagon mosaic anonymizer renders cleanly
        let mut hex_layer = blk_layer.clone();
        hex_layer.anon_blackout = false;
        hex_layer.anon_mosaic = true;
        hex_layer.anon_mosaic_size = 12.0;
        hex_layer.anon_mosaic_shape = MosaicShape::Hexagon;
        let hex_bgra = lin.render_bgra8(&EditSettings {
            layers: vec![hex_layer],
            ..Default::default()
        });
        assert_eq!(hex_bgra.len(), w * h * 4);

        // 4. Selective paste with layers=true preserves materialized linked anonymizer on target
        let mut src_mask = MaskLayer::new(crate::layer_id::LayerId::legacy(10), MaskKind::Radial, "Face".to_string());
        src_mask.cx = 0.4;
        src_mask.cy = 0.4;
        let mut linked_anon = MaskLayer::new(crate::layer_id::LayerId::legacy(11), MaskKind::Radial, "Anon".to_string());
        linked_anon.linked_mask_id = Some(crate::layer_id::LayerId::legacy(10));
        linked_anon.anonymizer_enabled = true;
        linked_anon.anon_blackout = true;
        let mut dst = EditSettings {
            layers: vec![src_mask, linked_anon],
            ..Default::default()
        };
        let paste_src = EditSettings {
            layers: vec![MaskLayer::new(crate::layer_id::LayerId::legacy(1), MaskKind::Linear, "Sky".to_string())],
            ..Default::default()
        };
        dst.apply_selective(
            &paste_src,
            SelectiveEditMask {
                layers: true,
                ..Default::default()
            },
        );
        assert!(dst.has_active_redactions(), "paste must preserve target anonymizer");
        let kept = dst.layers.iter().find(|l| l.is_active_anonymizer()).unwrap();
        assert!(kept.linked_mask_id.is_none(), "preserved anonymizer must materialize linked source");
        assert!((kept.cx - 0.4).abs() < 1e-4, "materialized geometry must match original source");
    }
}

#[cfg(test)]
mod gpu_linear_parity_tests {
    use super::*;

    fn gradient_image(w: u32, h: u32) -> LinearImage {
        let mut pixels = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let u = x as f32 / (w - 1) as f32;
                let v = y as f32 / (h - 1) as f32;
                pixels.push(u * 2.6);
                pixels.push(v * 1.8);
                pixels.push(((1.0 - u) * 0.9 + v * 1.2).min(3.0));
            }
        }
        LinearImage::new(w, h, pixels)
    }

    fn cpu_reference(img: &LinearImage, s: &EditSettings, hdr_vis: bool) -> (Vec<u8>, Vec<f32>) {
        let (w, h, params, _, lin) = img.render_linear_pipeline_geometry_applied(s, true);
        let bgra = encode_linear_to_display_bgra(&lin, w as usize, h as usize, s, &params, hdr_vis);
        (bgra, lin)
    }

    fn gpu_render(
        img: &LinearImage,
        s: &EditSettings,
        hdr_vis: bool,
        out: crate::gpu_edits::GpuLinearOutput,
    ) -> Option<crate::gpu_edits::GpuLinearRender> {
        let params = PrecomputedParams::from_settings(s);
        let luts = linear_curve_luts(s, &params).map(|l| pack_linear_curve_luts_for_gpu(&l));
        crate::gpu_edits::render_linear_display_gpu(img, s, &params, luts.as_deref(), hdr_vis, out)
    }

    fn cases() -> Vec<(&'static str, EditSettings, bool)> {
        let base = EditSettings {
            exposure: 0.4,
            contrast: 15.0,
            highlights: -25.0,
            shadows: 20.0,
            highlight_recovery: 50.0,
            temperature: 12.0,
            vibrance: 18.0,
            vignette_amount: -30.0,
            tone_curve: [0.0, 0.2, 0.5, 0.8, 1.0],
            tone_curve_g: [0.02, 0.27, 0.52, 0.76, 0.97],
            ..EditSettings::default()
        };
        let agx = EditSettings { tone_mapping: ToneMappingMode::AgX, ..base.clone() };
        let hdr = EditSettings { hdr_enabled: true, hdr_headroom_stops: 2.0, ..base.clone() };
        let plain = EditSettings { exposure: 0.8, ..EditSettings::default() };
        vec![
            ("sdr", base, false),
            ("agx", agx, false),
            ("hdr", hdr.clone(), false),
            ("hdr_visualize", hdr, true),
            ("plain", plain, false),
        ]
    }

    #[test]
    fn gpu_linear_kernel_matches_cpu_pipeline() {
        let img = gradient_image(160, 96);
        for (name, s, hdr_vis) in cases() {
            let Some(gpu) = gpu_render(&img, &s, hdr_vis, crate::gpu_edits::GpuLinearOutput::Full) else {
                eprintln!("no GPU adapter; skipping linear parity ({name})");
                return;
            };
            let (cpu_bgra, cpu_lin) = cpu_reference(&img, &s, hdr_vis);
            assert_eq!(gpu.bgra.len(), cpu_bgra.len(), "{name}");
            let max_bgra = gpu
                .bgra
                .iter()
                .zip(&cpu_bgra)
                .map(|(g, c)| (*g as i32 - *c as i32).abs())
                .max()
                .unwrap_or(0);
            assert!(max_bgra <= 2, "{name}: GPU vs CPU BGRA delta {max_bgra}");
            assert_eq!((gpu.linear.width, gpu.linear.height), (img.width, img.height), "{name}");
            let max_lin = gpu
                .linear
                .pixels
                .iter()
                .zip(&cpu_lin)
                .map(|(g, c)| (g - c).abs() / c.abs().max(1.0))
                .fold(0.0f32, f32::max);
            assert!(max_lin < 2e-3, "{name}: GPU vs CPU linear delta {max_lin}");
        }
    }

    #[test]
    fn gpu_decimated_linear_matches_cpu_decimation() {
        let img = gradient_image(160, 96);
        let s = cases().remove(0).1;
        let Some(gpu) = gpu_render(&img, &s, false, crate::gpu_edits::GpuLinearOutput::Decimated(50)) else {
            return;
        };
        let (_, cpu_lin) = cpu_reference(&img, &s, false);
        let cpu = decimate_linear(&cpu_lin, img.width, img.height, 50);
        assert_eq!((gpu.linear.width, gpu.linear.height), (cpu.width, cpu.height));
        assert!(gpu.linear.width <= 50 && gpu.linear.height <= 50);
        for (g, c) in gpu.linear.pixels.iter().zip(&cpu.pixels) {
            assert!((g - c).abs() / c.abs().max(1.0) < 2e-3);
        }
    }

    #[test]
    fn scope_proxy_preview_returns_small_linear_and_same_bgra() {
        let img = gradient_image(320, 200);
        let s = cases().remove(0).1;
        let (w, h, full_bgra, full_lin) =
            img.render_with_linear_output_geometry_applied(&s, None, false, true, false, LinearOutputNeed::Full);
        let (pw, ph, proxy_bgra, proxy_lin) = img.render_with_linear_output_geometry_applied(
            &s,
            None,
            false,
            true,
            false,
            LinearOutputNeed::ScopeProxy(64),
        );
        assert_eq!((w, h), (pw, ph));
        assert_eq!(full_bgra, proxy_bgra);
        assert_eq!((full_lin.width, full_lin.height), (w, h));
        assert!(proxy_lin.width <= 64 && proxy_lin.height <= 64);
        assert_eq!(proxy_lin.pixels.len(), (proxy_lin.width * proxy_lin.height * 3) as usize);
    }
}

#[cfg(test)]
mod preview_perf_bench {
    use super::*;
    use std::time::Instant;

    /// `cargo test --release preview_perf_bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn drag_frame_timings_at_working_resolution() {
        let (w, h) = (2560u32, 1707u32);
        let mut pixels = Vec::with_capacity((w * h * 3) as usize);
        for i in 0..(w * h) {
            let f = (i % 4093) as f32 / 4093.0;
            pixels.extend_from_slice(&[f * 1.6, f * 0.9, (1.0 - f) * 1.2]);
        }
        let img = LinearImage::new(w, h, pixels);
        let mut s = EditSettings {
            contrast: 12.0,
            shadows: 20.0,
            vignette_amount: -20.0,
            tone_curve: [0.0, 0.22, 0.5, 0.8, 1.0],
            ..EditSettings::default()
        };
        eprintln!("backend: {}", crate::gpu_edits::gpu_backend_label());
        let time = |label: &str, f: &mut dyn FnMut(f32)| {
            f(0.0); // warm up (GPU init + source upload)
            let n = 20;
            let t0 = Instant::now();
            for i in 0..n {
                f(i as f32 / n as f32);
            }
            eprintln!("{label:<48} {:>7.1} ms/frame", t0.elapsed().as_secs_f64() * 1000.0 / n as f64);
        };
        time("old drag path (CPU linear, full linear out)", &mut |e| {
            s.exposure = e;
            let (ow, oh, params, _, lin) = img.render_linear_pipeline_geometry_applied(&s, true);
            let _ = encode_linear_to_display_bgra(&lin, ow as usize, oh as usize, &s, &params, false);
        });
        time("new drag path (GPU base kernel)", &mut |e| {
            s.exposure = e;
            let _ = img.render_base_bgra8_geometry_applied(&s);
        });
        time("new linear path (GPU, scope-proxy linear)", &mut |e| {
            s.exposure = e;
            let _ = img.render_with_linear_output_geometry_applied(
                &s, None, false, true, false, LinearOutputNeed::ScopeProxy(1024),
            );
        });
        time("new linear path (GPU, full linear readback)", &mut |e| {
            s.exposure = e;
            let _ = img.render_with_linear_output_geometry_applied(
                &s, None, false, true, false, LinearOutputNeed::Full,
            );
        });
        let rotated = EditSettings { rotation_quarter_turns: 1, straighten_degrees: 2.0, ..s.clone() };
        time("old: geometry re-applied every frame (rot+straighten)", &mut |_| {
            let _ = img.apply_geometry(&rotated, true);
        });
    }
}
