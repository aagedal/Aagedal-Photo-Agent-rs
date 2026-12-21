use crate::geo::{
    LocationVerificationStatus, ReverseGeocodeResult, format_dms, verify_iptc_against_geocode,
};
use crate::metadata::{PhotoMetadata, TechnicalMeta};
use crate::templates::app_config_dir;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnalysisWorkspaceMode {
    #[default]
    PixelAnalysis,
    OsintEvidence,
}

impl AnalysisWorkspaceMode {
    pub const ALL: [Self; 2] = [Self::PixelAnalysis, Self::OsintEvidence];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::PixelAnalysis => "Pixel Analysis",
            Self::OsintEvidence => "OSINT & Evidence",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnalysisPixelChannel {
    #[default]
    Rgb,
    Red,
    Green,
    Blue,
    Luma,
}

impl AnalysisPixelChannel {
    #[allow(dead_code)]
    pub const ALL: [Self; 5] = [Self::Rgb, Self::Red, Self::Green, Self::Blue, Self::Luma];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Red => "Red",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Luma => "Luma",
        }
    }

    #[allow(dead_code)]
    pub fn next(self) -> Self {
        match self {
            Self::Rgb => Self::Red,
            Self::Red => Self::Green,
            Self::Green => Self::Blue,
            Self::Blue => Self::Luma,
            Self::Luma => Self::Rgb,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnalysisPixelViewMode {
    #[default]
    Normal,
    ErrorLevel,
    EdgeSobel,
    NoiseResidual,
    LevelSweep,
    FalseColor,
}

impl AnalysisPixelViewMode {
    #[allow(dead_code)]
    pub const ALL: [Self; 6] = [
        Self::Normal,
        Self::ErrorLevel,
        Self::EdgeSobel,
        Self::NoiseResidual,
        Self::LevelSweep,
        Self::FalseColor,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::ErrorLevel => "ELA Residual",
            Self::EdgeSobel => "Edge Magnitude",
            Self::NoiseResidual => "Noise Residual",
            Self::LevelSweep => "Level Sweep",
            Self::FalseColor => "False Color IRE",
        }
    }

    #[allow(dead_code)]
    pub fn next(self) -> Self {
        match self {
            Self::Normal => Self::ErrorLevel,
            Self::ErrorLevel => Self::EdgeSobel,
            Self::EdgeSobel => Self::NoiseResidual,
            Self::NoiseResidual => Self::LevelSweep,
            Self::LevelSweep => Self::FalseColor,
            Self::FalseColor => Self::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnalysisInspectorTab {
    #[default]
    Evidence,
    Scopes,
    Metadata,
    Notes,
}

impl AnalysisInspectorTab {
    pub const ALL: [Self; 4] = [Self::Evidence, Self::Scopes, Self::Metadata, Self::Notes];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Evidence => "Evidence",
            Self::Scopes => "Scopes",
            Self::Metadata => "Metadata",
            Self::Notes => "Notes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceSeverity {
    Ok,
    Info,
    Warning,
}

#[derive(Debug, Clone)]
pub struct EvidenceFinding {
    pub title: String,
    pub detail: String,
    pub tooltip: Option<String>,
    pub severity: EvidenceSeverity,
}

fn format_bytes_human(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Compute forensic findings from source file metadata, technical EXIF, optional SHA-256,
/// and optional reverse-geocoded location verification.
pub fn build_evidence_findings(
    path: &Path,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    sha256_hex: Option<&str>,
    geocode: Option<&ReverseGeocodeResult>,
) -> Vec<EvidenceFinding> {
    let mut findings = Vec::new();

    if tech.has_c2pa {
        let generator = tech
            .c2pa_claim_generator
            .as_deref()
            .unwrap_or("Claim present");
        let detail = if tech.c2pa_edited {
            format!("Edited · {generator}")
        } else {
            generator.to_string()
        };
        let tip = if tech.c2pa_edited {
            format!("C2PA Content Credentials present ({generator}) — edited assertion recorded.")
        } else {
            format!("C2PA Content Credentials verified ({generator}).")
        };
        findings.push(EvidenceFinding {
            title: "C2PA".to_string(),
            detail,
            tooltip: Some(tip),
            severity: EvidenceSeverity::Ok,
        });
    } else {
        findings.push(EvidenceFinding {
            title: "C2PA".to_string(),
            detail: "None".to_string(),
            tooltip: Some("No C2PA Content Credentials manifest detected in source file.".to_string()),
            severity: EvidenceSeverity::Info,
        });
    }

    if let Some(ref sw) = tech.software {
        let lower = sw.to_ascii_lowercase();
        let is_editor = lower.contains("photoshop")
            || lower.contains("lightroom")
            || lower.contains("gimp")
            || lower.contains("affinity")
            || lower.contains("capture one")
            || lower.contains("midjourney")
            || lower.contains("stable diffusion");
        findings.push(EvidenceFinding {
            title: "Software".to_string(),
            detail: sw.clone(),
            tooltip: Some(if is_editor {
                format!("Editing or synthetic software tag detected: {sw}")
            } else {
                format!("Camera firmware / software tag: {sw}")
            }),
            severity: if is_editor {
                EvidenceSeverity::Warning
            } else {
                EvidenceSeverity::Info
            },
        });
    }

    match (&tech.captured, &tech.modified) {
        (Some(cap), Some(mod_t)) if cap != mod_t => {
            findings.push(EvidenceFinding {
                title: "Timestamp".to_string(),
                detail: format!("Delta · {cap}"),
                tooltip: Some(format!("Captured: {cap} · File/EXIF Modified: {mod_t}")),
                severity: EvidenceSeverity::Warning,
            });
        }
        (Some(cap), _) => {
            findings.push(EvidenceFinding {
                title: "Timestamp".to_string(),
                detail: cap.clone(),
                tooltip: Some(format!("EXIF DateTimeOriginal: {cap}")),
                severity: EvidenceSeverity::Ok,
            });
        }
        _ => {
            findings.push(EvidenceFinding {
                title: "Timestamp".to_string(),
                detail: "Missing".to_string(),
                tooltip: Some("No EXIF DateTimeOriginal recorded in source file.".to_string()),
                severity: EvidenceSeverity::Warning,
            });
        }
    }

    let eff_lat = meta.gps_latitude.or(tech.gps_latitude);
    let eff_lon = meta.gps_longitude.or(tech.gps_longitude);
    let eff_alt = meta.gps_altitude.or(tech.gps_altitude);
    if let (Some(lat), Some(lon)) = (eff_lat, eff_lon) {
        let alt_s = eff_alt
            .map(|a| format!(" · {a:.0}m"))
            .unwrap_or_default();
        findings.push(EvidenceFinding {
            title: "GPS".to_string(),
            detail: format!("{lat:.5}, {lon:.5}{alt_s}"),
            tooltip: Some(format!("Decimal: {lat:.6}, {lon:.6} · DMS: {}{alt_s}", format_dms(lat, lon))),
            severity: EvidenceSeverity::Ok,
        });
        if let Some(geo) = geocode {
            let ver = verify_iptc_against_geocode(&meta.location_created, &meta.location_shown, geo);
            findings.push(EvidenceFinding {
                title: "Geolocation".to_string(),
                detail: ver.summary,
                tooltip: Some(ver.detail),
                severity: match ver.status {
                    LocationVerificationStatus::Match => EvidenceSeverity::Ok,
                    LocationVerificationStatus::Mismatch => EvidenceSeverity::Warning,
                    LocationVerificationStatus::Unfilled => EvidenceSeverity::Info,
                },
            });
        }
    } else {
        findings.push(EvidenceFinding {
            title: "GPS".to_string(),
            detail: "Not embedded".to_string(),
            tooltip: Some("No embedded EXIF/XMP GPS coordinates found. Use the OSINT map to probe or set location.".to_string()),
            severity: EvidenceSeverity::Info,
        });
    }

    if let Some(cam) = tech.camera.as_deref() {
        let mut detail = cam.to_string();
        if let Some(lens) = tech.lens.as_deref() {
            detail.push_str(" · ");
            detail.push_str(lens);
        }
        findings.push(EvidenceFinding {
            title: "Device".to_string(),
            detail: detail.clone(),
            tooltip: Some(format!("Capture device: {detail}")),
            severity: EvidenceSeverity::Ok,
        });
    }

    if let Some(hash) = sha256_hex {
        let short = if hash.len() > 24 {
            format!("{}…{}", &hash[..10], &hash[hash.len() - 8..])
        } else {
            hash.to_string()
        };
        let size_note = std::fs::metadata(path)
            .map(|md| format!(" · {}", format_bytes_human(md.len())))
            .unwrap_or_default();
        findings.push(EvidenceFinding {
            title: "SHA-256".to_string(),
            detail: format!("{short}{size_note}"),
            tooltip: Some(format!("Source SHA-256: {hash}")),
            severity: EvidenceSeverity::Info,
        });
    } else if let Ok(md) = std::fs::metadata(path) {
        findings.push(EvidenceFinding {
            title: "File Size".to_string(),
            detail: format_bytes_human(md.len()),
            tooltip: Some(format!("Exact size: {} bytes", md.len())),
            severity: EvidenceSeverity::Info,
        });
    }

    findings
}

/// Apply channel isolation and forensic pixel view mode to an input BGRA8 image buffer.
pub fn render_analysis_bgra8(
    src_bgra: &[u8],
    w: u32,
    h: u32,
    view_mode: AnalysisPixelViewMode,
    channel: AnalysisPixelChannel,
    sweep_center: u8,
) -> Vec<u8> {
    let width = w as usize;
    let height = h as usize;
    let expected = width.saturating_mul(height).saturating_mul(4);
    if width == 0 || height == 0 || src_bgra.len() < expected {
        return Vec::new();
    }
    let src = &src_bgra[..expected];

    #[inline(always)]
    fn isolate_bgr(b: u8, g: u8, r: u8, channel: AnalysisPixelChannel) -> (u8, u8, u8) {
        match channel {
            AnalysisPixelChannel::Rgb => (b, g, r),
            AnalysisPixelChannel::Red => (r, r, r),
            AnalysisPixelChannel::Green => (g, g, g),
            AnalysisPixelChannel::Blue => (b, b, b),
            AnalysisPixelChannel::Luma => {
                let y = ((54u32 * r as u32 + 183u32 * g as u32 + 19u32 * b as u32) >> 8) as u8;
                (y, y, y)
            }
        }
    }

    // Single-pass fused modes (zero intermediate buffer, Rayon-parallelized)
    match view_mode {
        AnalysisPixelViewMode::Normal => {
            let mut out = vec![0u8; expected];
            out.par_chunks_mut(4096 * 4)
                .zip(src.par_chunks(4096 * 4))
                .for_each(|(dst_c, src_c)| {
                    for (d, s) in dst_c.chunks_exact_mut(4).zip(src_c.chunks_exact(4)) {
                        let (ob, og, or) = isolate_bgr(s[0], s[1], s[2], channel);
                        d[0] = ob;
                        d[1] = og;
                        d[2] = or;
                        d[3] = 255;
                    }
                });
            return out;
        }
        AnalysisPixelViewMode::LevelSweep => {
            // Narrow 32-level luminance window centered on `sweep_center` via 256-byte LUT
            let lo = sweep_center as i32 - 20;
            let mut lut = [0u8; 256];
            for (v, slot) in lut.iter_mut().enumerate() {
                *slot = ((v as i32 - lo) * 255 / 40).clamp(0, 255) as u8;
            }
            let mut out = vec![0u8; expected];
            out.par_chunks_mut(4096 * 4)
                .zip(src.par_chunks(4096 * 4))
                .for_each(|(dst_c, src_c)| {
                    for (d, s) in dst_c.chunks_exact_mut(4).zip(src_c.chunks_exact(4)) {
                        let (ob, og, or) = isolate_bgr(s[0], s[1], s[2], channel);
                        d[0] = lut[ob as usize];
                        d[1] = lut[og as usize];
                        d[2] = lut[or as usize];
                        d[3] = 255;
                    }
                });
            return out;
        }
        AnalysisPixelViewMode::FalseColor => {
            // Broadcast IRE false-color luminance exposure map via 256-entry BGR LUT
            let mut lut = [[0u8; 3]; 256];
            for (luma, slot) in lut.iter_mut().enumerate() {
                let (cr, cg, cb) = match luma as u8 {
                    0..=12 => (120, 40, 210),     // Crushed blacks (purple)
                    13..=36 => (35, 95, 225),     // Deep shadows (blue)
                    37..=76 => (40, 175, 195),    // Shadows (cyan)
                    77..=118 => (65, 180, 95),    // Mid-low / 18% gray (green)
                    119..=158 => (145, 145, 152), // Neutral midtones (gray)
                    159..=196 => (225, 165, 195), // Skin highlights (pink)
                    197..=232 => (240, 210, 55),  // Bright highlights (yellow)
                    _ => (235, 55, 55),           // Clipped highlights (red)
                };
                *slot = [cb, cg, cr];
            }
            let mut out = vec![0u8; expected];
            out.par_chunks_mut(4096 * 4)
                .zip(src.par_chunks(4096 * 4))
                .for_each(|(dst_c, src_c)| {
                    for (d, s) in dst_c.chunks_exact_mut(4).zip(src_c.chunks_exact(4)) {
                        let luma = match channel {
                            AnalysisPixelChannel::Red => s[2],
                            AnalysisPixelChannel::Green => s[1],
                            AnalysisPixelChannel::Blue => s[0],
                            AnalysisPixelChannel::Rgb | AnalysisPixelChannel::Luma => {
                                ((54u32 * s[2] as u32 + 183u32 * s[1] as u32 + 19u32 * s[0] as u32)
                                    >> 8) as u8
                            }
                        };
                        let c = lut[luma as usize];
                        d[0] = c[0];
                        d[1] = c[1];
                        d[2] = c[2];
                        d[3] = 255;
                    }
                });
            return out;
        }
        AnalysisPixelViewMode::EdgeSobel => {
            // Build compact 1-byte/px luma plane once in parallel (eliminates 8x redundant luma calc)
            let mut luma = vec![0u8; width * height];
            luma.par_chunks_mut(4096)
                .zip(src.par_chunks(4096 * 4))
                .for_each(|(dst_l, src_c)| {
                    for (dl, s) in dst_l.iter_mut().zip(src_c.chunks_exact(4)) {
                        *dl = match channel {
                            AnalysisPixelChannel::Red => s[2],
                            AnalysisPixelChannel::Green => s[1],
                            AnalysisPixelChannel::Blue => s[0],
                            AnalysisPixelChannel::Rgb | AnalysisPixelChannel::Luma => {
                                ((54u32 * s[2] as u32 + 183u32 * s[1] as u32 + 19u32 * s[0] as u32)
                                    >> 8) as u8
                            }
                        };
                    }
                });

            let mut out = vec![0u8; expected];
            let stride = width * 4;
            out.par_chunks_mut(stride)
                .enumerate()
                .for_each(|(y, out_row)| {
                    if y == 0 || y + 1 >= height {
                        return;
                    }
                    let r_prev = &luma[(y - 1) * width..y * width];
                    let r_curr = &luma[y * width..(y + 1) * width];
                    let r_next = &luma[(y + 1) * width..(y + 2) * width];
                    for x in 1..width.saturating_sub(1) {
                        let tl = r_prev[x - 1] as i32;
                        let tc = r_prev[x] as i32;
                        let tr = r_prev[x + 1] as i32;
                        let ml = r_curr[x - 1] as i32;
                        let mr = r_curr[x + 1] as i32;
                        let bl = r_next[x - 1] as i32;
                        let bc = r_next[x] as i32;
                        let br = r_next[x + 1] as i32;
                        let gx = -tl + tr - 2 * ml + 2 * mr - bl + br;
                        let gy = -tl - 2 * tc - tr + bl + 2 * bc + br;
                        let mag = (((gx * gx + gy * gy) as f32).sqrt() * 0.85).min(255.0) as u8;
                        let idx = x * 4;
                        out_row[idx] = mag;
                        out_row[idx + 1] = mag;
                        out_row[idx + 2] = mag;
                        out_row[idx + 3] = 255;
                    }
                });
            return out;
        }
        AnalysisPixelViewMode::ErrorLevel => {
            // Fast 8x8 DCT-block boundary & local recompression residual amplification (single pass)
            let mut out = vec![0u8; expected];
            let stride = width * 4;
            out.par_chunks_mut(stride)
                .enumerate()
                .for_each(|(y, out_row)| {
                    let cy = ((y & !7) + 4).min(height - 1);
                    let src_row = &src[y * stride..(y + 1) * stride];
                    let ref_row = &src[cy * stride..(cy + 1) * stride];
                    for x in 0..width {
                        let cx = ((x & !7) + 4).min(width - 1);
                        let o = x * 4;
                        let co = cx * 4;
                        let (b0, g0, r0) = isolate_bgr(src_row[o], src_row[o + 1], src_row[o + 2], channel);
                        let (bc, gc, rc) = isolate_bgr(ref_row[co], ref_row[co + 1], ref_row[co + 2], channel);
                        let db = (b0 as i32 - bc as i32).abs();
                        let dg = (g0 as i32 - gc as i32).abs();
                        let dr = (r0 as i32 - rc as i32).abs();
                        out_row[o] = (db * 6).min(255) as u8;
                        out_row[o + 1] = (dg * 6).min(255) as u8;
                        out_row[o + 2] = (dr * 6).min(255) as u8;
                        out_row[o + 3] = 255;
                    }
                });
            return out;
        }
        AnalysisPixelViewMode::NoiseResidual => {}
    }

    // NoiseResidual: isolate channels in parallel once, then run parallel unrolled 3x3 high-pass
    let mut chan_buf = vec![0u8; expected];
    chan_buf
        .par_chunks_mut(4096 * 4)
        .zip(src.par_chunks(4096 * 4))
        .for_each(|(dst_c, src_c)| {
            for (d, s) in dst_c.chunks_exact_mut(4).zip(src_c.chunks_exact(4)) {
                let (ob, og, or) = isolate_bgr(s[0], s[1], s[2], channel);
                d[0] = ob;
                d[1] = og;
                d[2] = or;
                d[3] = 255;
            }
        });

    let mut out = vec![0u8; expected];
    let stride = width * 4;
    out.par_chunks_mut(stride)
        .enumerate()
        .for_each(|(y, out_row)| {
            if y == 0 || y + 1 >= height {
                return;
            }
            let r_prev = &chan_buf[(y - 1) * stride..y * stride];
            let r_curr = &chan_buf[y * stride..(y + 1) * stride];
            let r_next = &chan_buf[(y + 1) * stride..(y + 2) * stride];
            for x in 1..width.saturating_sub(1) {
                let l = (x - 1) * 4;
                let c = x * 4;
                let r = (x + 1) * 4;
                for ch in 0..3 {
                    let sum = r_prev[l + ch] as i32
                        + r_prev[c + ch] as i32
                        + r_prev[r + ch] as i32
                        + r_curr[l + ch] as i32
                        + r_curr[c + ch] as i32
                        + r_curr[r + ch] as i32
                        + r_next[l + ch] as i32
                        + r_next[c + ch] as i32
                        + r_next[r + ch] as i32;
                    let mean = sum / 9;
                    let diff = (r_curr[c + ch] as i32 - mean) * 8 + 128;
                    out_row[c + ch] = diff.clamp(0, 255) as u8;
                }
                out_row[c + 3] = 255;
            }
        });
    out
}

/// Crop a normalized `[0..1]` rectangle from a BGRA8 image for region-scoped scopes.
pub fn crop_bgra8_region(
    src_bgra: &[u8],
    w: u32,
    h: u32,
    region: [f32; 4], // [x0, y0, x1, y1] normalized
) -> (Vec<u8>, u32, u32) {
    let x0 = ((region[0].min(region[2]).clamp(0.0, 1.0)) * w as f32).floor() as u32;
    let y0 = ((region[1].min(region[3]).clamp(0.0, 1.0)) * h as f32).floor() as u32;
    let x1 = ((region[0].max(region[2]).clamp(0.0, 1.0)) * w as f32).ceil() as u32;
    let y1 = ((region[1].max(region[3]).clamp(0.0, 1.0)) * h as f32).ceil() as u32;
    let cw = x1.saturating_sub(x0).max(1).min(w);
    let ch = y1.saturating_sub(y0).max(1).min(h);
    let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
    for ry in 0..ch {
        let sy = (y0 + ry).min(h - 1) as usize;
        let src_start = (sy * w as usize + x0 as usize) * 4;
        let dst_start = (ry as usize * cw as usize) * 4;
        let row_bytes = cw as usize * 4;
        if src_start + row_bytes <= src_bgra.len() {
            out[dst_start..dst_start + row_bytes]
                .copy_from_slice(&src_bgra[src_start..src_start + row_bytes]);
        }
    }
    (out, cw, ch)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisNotesStore {
    pub notes_by_path: BTreeMap<String, Vec<String>>,
}

pub fn analysis_notes_path() -> PathBuf {
    app_config_dir().join("analysis_notes.json")
}

pub fn load_analysis_notes() -> AnalysisNotesStore {
    let path = analysis_notes_path();
    std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_analysis_notes(store: &AnalysisNotesStore) {
    let path = analysis_notes_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(store) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AnalysisAnnotationTool {
    #[default]
    Select,
    Box,
    Pin,
    Measure,
}

impl AnalysisAnnotationTool {
    pub const ALL: [Self; 4] = [Self::Select, Self::Box, Self::Pin, Self::Measure];

    pub fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Box => "Box",
            Self::Pin => "Pin #",
            Self::Measure => "Measure",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisAnnotation {
    pub id: u64,
    pub tool: AnalysisAnnotationTool,
    /// Normalized [0..1] start/anchor point
    pub x0: f32,
    pub y0: f32,
    /// Normalized [0..1] end point (for Box / Measure)
    pub x1: f32,
    pub y1: f32,
    pub label: String,
    pub color_hex: u32,
    pub visible: bool,
}

impl Default for AnalysisAnnotation {
    fn default() -> Self {
        Self {
            id: 0,
            tool: AnalysisAnnotationTool::Pin,
            x0: 0.5,
            y0: 0.5,
            x1: 0.5,
            y1: 0.5,
            label: String::new(),
            color_hex: 0xf59e0b,
            visible: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisAnnotationsStore {
    pub next_id: u64,
    pub by_path: BTreeMap<String, Vec<AnalysisAnnotation>>,
}

impl AnalysisAnnotationsStore {
    pub fn add(&mut self, path_key: &str, mut ann: AnalysisAnnotation) -> u64 {
        self.next_id = self.next_id.saturating_add(1).max(1);
        ann.id = self.next_id;
        let list = self.by_path.entry(path_key.to_string()).or_default();
        if ann.label.trim().is_empty() {
            ann.label = match ann.tool {
                AnalysisAnnotationTool::Pin => format!("#{}", list.len() + 1),
                AnalysisAnnotationTool::Box => format!("Region {}", list.len() + 1),
                AnalysisAnnotationTool::Measure => format!("Span {}", list.len() + 1),
                AnalysisAnnotationTool::Select => format!("Item {}", list.len() + 1),
            };
        }
        let id = ann.id;
        list.push(ann);
        id
    }

    pub fn remove(&mut self, path_key: &str, id: u64) {
        if let Some(list) = self.by_path.get_mut(path_key) {
            list.retain(|a| a.id != id);
        }
    }

    pub fn toggle_visible(&mut self, path_key: &str, id: u64) {
        if let Some(list) = self.by_path.get_mut(path_key)
            && let Some(a) = list.iter_mut().find(|a| a.id == id)
        {
            a.visible = !a.visible;
        }
    }
}

pub fn analysis_annotations_path() -> PathBuf {
    app_config_dir().join("analysis_annotations.json")
}

pub fn load_analysis_annotations() -> AnalysisAnnotationsStore {
    let path = analysis_annotations_path();
    std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_analysis_annotations(store: &AnalysisAnnotationsStore) {
    let path = analysis_annotations_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(store) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// Build a self-contained Markdown forensic evidence report for an analyzed photo.
pub fn build_analysis_report_markdown(
    file_name: &str,
    path: &Path,
    findings: &[EvidenceFinding],
    annotations: &[AnalysisAnnotation],
    notes: &[String],
    img_dims: Option<(u32, u32)>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Forensic Analysis Report — {file_name}\n\n"));
    out.push_str(&format!("- **File:** `{}`\n", path.display()));
    if let Some((w, h)) = img_dims {
        out.push_str(&format!("- **Dimensions:** {w} × {h} px\n"));
    }
    out.push_str("\n## Evidence Findings\n\n");
    for f in findings {
        let sev = match f.severity {
            EvidenceSeverity::Ok => "OK",
            EvidenceSeverity::Warning => "WARN",
            EvidenceSeverity::Info => "INFO",
        };
        out.push_str(&format!("- **[{sev}] {}:** {}\n", f.title, f.detail));
    }
    if !annotations.is_empty() {
        out.push_str("\n## Markup Annotations\n\n");
        for a in annotations {
            let extra = if a.tool == AnalysisAnnotationTool::Measure
                && let Some((w, h)) = img_dims
            {
                let dx = (a.x1 - a.x0) * w as f32;
                let dy = (a.y1 - a.y0) * h as f32;
                format!(" ({:.1} px)", (dx * dx + dy * dy).sqrt())
            } else {
                String::new()
            };
            out.push_str(&format!(
                "- **{}** ({}) at ({:.3}, {:.3})→({:.3}, {:.3}){extra}\n",
                a.label,
                a.tool.label(),
                a.x0,
                a.y0,
                a.x1,
                a.y1
            ));
        }
    }
    if !notes.is_empty() {
        out.push_str("\n## Investigation Notes\n\n");
        for (i, n) in notes.iter().enumerate() {
            out.push_str(&format!("{}. {}\n", i + 1, n));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_pixel_modes_preserve_buffer_dimensions() {
        let w = 16u32;
        let h = 16u32;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for i in (0..buf.len()).step_by(4) {
            buf[i] = 40;
            buf[i + 1] = 120;
            buf[i + 2] = 200;
            buf[i + 3] = 255;
        }
        for mode in AnalysisPixelViewMode::ALL {
            for chan in AnalysisPixelChannel::ALL {
                let out = render_analysis_bgra8(&buf, w, h, mode, chan, 128);
                assert_eq!(out.len(), buf.len());
            }
        }
    }

    #[test]
    fn crop_region_extracts_subrect() {
        let w = 10u32;
        let h = 10u32;
        let buf = vec![200u8; (w * h * 4) as usize];
        let (cropped, cw, ch) = crop_bgra8_region(&buf, w, h, [0.2, 0.3, 0.7, 0.8]);
        assert_eq!(cw, 5);
        assert_eq!(ch, 5);
        assert_eq!(cropped.len(), (cw * ch * 4) as usize);
    }

    #[test]
    fn analysis_annotations_and_markdown_report_work() {
        let mut store = AnalysisAnnotationsStore::default();
        let key = "/shoots/IMG_001.JPG";
        let id1 = store.add(
            key,
            AnalysisAnnotation {
                tool: AnalysisAnnotationTool::Pin,
                x0: 0.25,
                y0: 0.40,
                x1: 0.25,
                y1: 0.40,
                label: "#1".into(),
                color_hex: 0xf59e0b,
                visible: true,
                ..AnalysisAnnotation::default()
            },
        );
        let id2 = store.add(
            key,
            AnalysisAnnotation {
                tool: AnalysisAnnotationTool::Measure,
                x0: 0.1,
                y0: 0.1,
                x1: 0.6,
                y1: 0.1,
                label: "Span".into(),
                color_hex: 0x22d3ee,
                visible: true,
                ..AnalysisAnnotation::default()
            },
        );
        assert_ne!(id1, id2);
        store.toggle_visible(key, id1);
        assert!(!store.by_path[key][0].visible);

        let findings = vec![EvidenceFinding {
            title: "C2PA".into(),
            detail: "Signed manifest verified".into(),
            severity: EvidenceSeverity::Ok,
            tooltip: None,
        }];
        let md = build_analysis_report_markdown(
            "IMG_001.JPG",
            Path::new(key),
            &findings,
            &store.by_path[key],
            &["Shadow angle matches 14:30 UTC".into()],
            Some((1000, 800)),
        );
        assert!(md.contains("# Forensic Analysis Report — IMG_001.JPG"));
        assert!(md.contains("[OK] C2PA"));
        assert!(md.contains("500.0 px"));
        assert!(md.contains("Shadow angle matches 14:30 UTC"));

        store.remove(key, id1);
        assert_eq!(store.by_path[key].len(), 1);
    }
}
