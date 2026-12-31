use crate::geo::{
    LocationVerificationStatus, ReverseGeocodeResult, format_dms, verify_iptc_against_geocode,
};
use crate::metadata::{PhotoMetadata, TechnicalMeta};
use crate::pdf::{PdfDocument, PdfFont, PdfPageFormat, wrap_text};
use crate::templates::app_config_dir;
use anyhow::{Result, anyhow};
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
            Self::PixelAnalysis => crate::tr!("Pixel Analysis"),
            Self::OsintEvidence => crate::tr!("OSINT & Evidence"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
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
            Self::Red => crate::tr!("Red"),
            Self::Green => crate::tr!("Green"),
            Self::Blue => crate::tr!("Blue"),
            Self::Luma => crate::tr!("Luma"),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AnalysisPixelViewMode {
    #[default]
    Normal,
    ErrorLevel,
    EdgeSobel,
    NoiseResidual,
    LevelSweep,
    FalseColor,
    CloneDetection,
}

impl AnalysisPixelViewMode {
    #[allow(dead_code)]
    pub const ALL: [Self; 7] = [
        Self::Normal,
        Self::ErrorLevel,
        Self::EdgeSobel,
        Self::NoiseResidual,
        Self::LevelSweep,
        Self::FalseColor,
        Self::CloneDetection,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => crate::tr!("Normal"),
            Self::ErrorLevel => crate::tr!("ELA Residual"),
            Self::EdgeSobel => crate::tr!("Edge Magnitude"),
            Self::NoiseResidual => crate::tr!("Noise Residual"),
            Self::LevelSweep => crate::tr!("Level Sweep"),
            Self::FalseColor => crate::tr!("False Color IRE"),
            Self::CloneDetection => crate::tr!("Clone Detection"),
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
            Self::FalseColor => Self::CloneDetection,
            Self::CloneDetection => Self::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnalysisInspectorTab {
    #[default]
    Evidence,
    Scopes,
    CloseUps,
    Metadata,
    Notes,
}

impl AnalysisInspectorTab {
    pub const ALL: [Self; 5] = [
        Self::Evidence,
        Self::Scopes,
        Self::CloseUps,
        Self::Metadata,
        Self::Notes,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Evidence => crate::tr!("Evidence"),
            Self::Scopes => crate::tr!("Scopes"),
            Self::CloseUps => crate::tr!("Close-Ups"),
            Self::Metadata => crate::tr!("Metadata"),
            Self::Notes => crate::tr!("Notes"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceSeverity {
    Ok,
    Info,
    Warning,
}

/// `ui_or_english!(localize, tr!("Key %@", arg))`: the text in the UI language when `localize`,
/// else the English key formatted, for reports that stay English. Written around a `tr!` so the
/// l10n tooling sees the key.
macro_rules! ui_or_english {
    ($localize:expr, tr!($key:literal $(, $arg:expr)* $(,)?)) => {{
        let args: &[&dyn std::fmt::Display] = &[$(&$arg),*];
        if $localize {
            crate::l10n::trf($key, args)
        } else {
            crate::l10n::format_swift($key, args)
        }
    }};
}
pub(crate) use ui_or_english;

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
///
/// `localize` gives the findings in the UI language for display. Reports pass `false`: they stay
/// English, since the PDF renderer's built-in fonts only cover Latin-1.
pub fn build_evidence_findings(
    path: &Path,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    sha256_hex: Option<&str>,
    geocode: Option<&ReverseGeocodeResult>,
    localize: bool,
) -> Vec<EvidenceFinding> {
    let mut findings = Vec::new();

    if tech.has_c2pa {
        let generator = tech
            .c2pa_claim_generator
            .as_deref()
            .map(str::to_string)
            .unwrap_or_else(|| ui_or_english!(localize, tr!("Claim present")));
        let detail = if tech.c2pa_edited {
            ui_or_english!(localize, tr!("Edited · %@", generator))
        } else {
            generator.clone()
        };
        let tip = if tech.c2pa_edited {
            ui_or_english!(
                localize,
                tr!("C2PA Content Credentials present (%@) — edited assertion recorded.", generator)
            )
        } else {
            ui_or_english!(localize, tr!("C2PA Content Credentials verified (%@).", generator))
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
            detail: ui_or_english!(localize, tr!("None")),
            tooltip: Some(ui_or_english!(
                localize,
                tr!("No C2PA Content Credentials manifest detected in source file.")
            )),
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
            title: ui_or_english!(localize, tr!("Software")),
            detail: sw.clone(),
            tooltip: Some(if is_editor {
                ui_or_english!(localize, tr!("Editing or synthetic software tag detected: %@", sw))
            } else {
                ui_or_english!(localize, tr!("Camera firmware / software tag: %@", sw))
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
                title: ui_or_english!(localize, tr!("Timestamp")),
                detail: ui_or_english!(localize, tr!("Delta · %@", cap)),
                tooltip: Some(ui_or_english!(
                    localize,
                    tr!("Captured: %1$@ · File/EXIF Modified: %2$@", cap, mod_t)
                )),
                severity: EvidenceSeverity::Warning,
            });
        }
        (Some(cap), _) => {
            findings.push(EvidenceFinding {
                title: ui_or_english!(localize, tr!("Timestamp")),
                detail: cap.clone(),
                tooltip: Some(ui_or_english!(localize, tr!("EXIF DateTimeOriginal: %@", cap))),
                severity: EvidenceSeverity::Ok,
            });
        }
        _ => {
            findings.push(EvidenceFinding {
                title: ui_or_english!(localize, tr!("Timestamp")),
                detail: ui_or_english!(localize, tr!("Missing")),
                tooltip: Some(ui_or_english!(
                    localize,
                    tr!("No EXIF DateTimeOriginal recorded in source file.")
                )),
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
            tooltip: Some(ui_or_english!(
                localize,
                tr!(
                    "Decimal: %1$@ · DMS: %2$@",
                    format!("{lat:.6}, {lon:.6}"),
                    format!("{}{alt_s}", format_dms(lat, lon))
                )
            )),
            severity: EvidenceSeverity::Ok,
        });
        if let Some(geo) = geocode {
            let ver = verify_iptc_against_geocode(
                &meta.location_created,
                &meta.location_shown,
                geo,
                localize,
            );
            findings.push(EvidenceFinding {
                title: ui_or_english!(localize, tr!("Geolocation")),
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
            detail: ui_or_english!(localize, tr!("Not embedded")),
            tooltip: Some(ui_or_english!(
                localize,
                tr!("No embedded EXIF/XMP GPS coordinates found. Use the OSINT map to probe or set location.")
            )),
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
            title: ui_or_english!(localize, tr!("Device")),
            detail: detail.clone(),
            tooltip: Some(ui_or_english!(localize, tr!("Capture device: %@", detail))),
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
            tooltip: Some(ui_or_english!(localize, tr!("Source SHA-256: %@", hash))),
            severity: EvidenceSeverity::Info,
        });
    } else if let Ok(md) = std::fs::metadata(path) {
        findings.push(EvidenceFinding {
            title: ui_or_english!(localize, tr!("File Size")),
            detail: format_bytes_human(md.len()),
            tooltip: Some(ui_or_english!(localize, tr!("Exact size: %lld bytes", md.len()))),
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
        AnalysisPixelViewMode::CloneDetection => {
            return render_clone_detection_bgra8(src, width, height);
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
    Ellipse,
    Polygon,
    Arrow,
    Pin,
    Text,
    Measure,
}

impl AnalysisAnnotationTool {
    pub const ALL: [Self; 8] = [
        Self::Select,
        Self::Box,
        Self::Ellipse,
        Self::Polygon,
        Self::Arrow,
        Self::Pin,
        Self::Text,
        Self::Measure,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Select => crate::tr!("Select"),
            Self::Box => crate::tr!("Box"),
            Self::Ellipse => crate::tr!("Ellipse"),
            Self::Polygon => crate::tr!("Polygon"),
            Self::Arrow => crate::tr!("Arrow"),
            Self::Pin => crate::tr!("Pin #"),
            Self::Text => crate::tr!("Text"),
            Self::Measure => crate::tr!("Measure"),
        }
    }

    /// The English name, for the Markdown report (reports stay English, like the findings).
    pub fn english_label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Box => "Box",
            Self::Ellipse => "Ellipse",
            Self::Polygon => "Polygon",
            Self::Arrow => "Arrow",
            Self::Pin => "Pin #",
            Self::Text => "Text",
            Self::Measure => "Measure",
        }
    }

    pub fn is_region(self) -> bool {
        matches!(self, Self::Box | Self::Ellipse | Self::Polygon)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnalysisAnnotation {
    pub id: u64,
    pub tool: AnalysisAnnotationTool,
    /// Normalized [0..1] start/anchor point
    pub x0: f32,
    pub y0: f32,
    /// Normalized [0..1] end point (for Box / Ellipse / Arrow / Measure)
    pub x1: f32,
    pub y1: f32,
    /// Optional on-curve midpoint anchor (`[0..1]`, top-left origin) for bendable Bézier arrows.
    /// When `None`, the arrow is straight; when `Some(m)`, renders as a smooth quadratic Bézier
    /// passing directly through `m` at `t = 0.5` (matching SwiftUI `AnalysisAnnotation.curveMidpoint`).
    pub curve_midpoint: Option<[f32; 2]>,
    /// Closed polygon vertices in normalized `[0..1]` top-left coordinates (for `AnalysisAnnotationTool::Polygon`).
    pub polygon_points: Vec<[f32; 2]>,
    pub label: String,
    pub note: String,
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
            curve_midpoint: None,
            polygon_points: Vec::new(),
            label: String::new(),
            note: String::new(),
            color_hex: 0xf59e0b,
            visible: true,
        }
    }
}

impl AnalysisAnnotation {
    /// Compute the axis-aligned normalized `[x0, y0, x1, y1]` bounding box of a polygon vertex list.
    pub fn polygon_bounds(pts: &[[f32; 2]]) -> Option<(f32, f32, f32, f32)> {
        if pts.is_empty() {
            return None;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &[x, y] in pts {
            min_x = min_x.min(x.clamp(0.0, 1.0));
            min_y = min_y.min(y.clamp(0.0, 1.0));
            max_x = max_x.max(x.clamp(0.0, 1.0));
            max_y = max_y.max(y.clamp(0.0, 1.0));
        }
        Some((min_x, min_y, max_x, max_y))
    }

    /// Sample dense points along every closed edge of a Polygon annotation in normalized `[0..1]` coordinates.
    pub fn sample_polygon_edges(&self, segs_per_edge: usize) -> Vec<[f32; 2]> {
        if self.polygon_points.len() < 2 {
            return self.polygon_points.clone();
        }
        let n = segs_per_edge.max(2);
        let mut out = Vec::with_capacity(self.polygon_points.len() * n);
        for i in 0..self.polygon_points.len() {
            let a = self.polygon_points[i];
            let b = self.polygon_points[(i + 1) % self.polygon_points.len()];
            for s in 0..n {
                let t = s as f32 / n as f32;
                out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        out
    }

    /// On-curve midpoint used for the draggable bend handle on Arrow annotations.
    pub fn effective_arrow_midpoint(&self) -> [f32; 2] {
        self.curve_midpoint
            .unwrap_or([(self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5])
    }

    /// Sample points along a straight or bendable quadratic Bézier arrow in normalized `[0..1]` space.
    /// Because the control point is `C = 2*M - 0.5*(P0 + P1)`, `B(0.5) == M` exactly.
    pub fn sample_arrow_points(&self, segments: usize) -> Vec<[f32; 2]> {
        let p0 = [self.x0, self.y0];
        let p1 = [self.x1, self.y1];
        let Some(m) = self.curve_midpoint else {
            return vec![p0, p1];
        };
        let n = segments.max(2);
        let c = [
            2.0 * m[0] - 0.5 * (p0[0] + p1[0]),
            2.0 * m[1] - 0.5 * (p0[1] + p1[1]),
        ];
        (0..=n)
            .map(|i| {
                let t = i as f32 / n as f32;
                let u = 1.0 - t;
                [
                    u * u * p0[0] + 2.0 * u * t * c[0] + t * t * p1[0],
                    u * u * p0[1] + 2.0 * u * t * c[1] + t * t * p1[1],
                ]
            })
            .collect()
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
        if ann.tool == AnalysisAnnotationTool::Polygon
            && let Some((bx0, by0, bx1, by1)) = AnalysisAnnotation::polygon_bounds(&ann.polygon_points)
        {
            ann.x0 = bx0;
            ann.y0 = by0;
            ann.x1 = bx1;
            ann.y1 = by1;
        }
        let list = self.by_path.entry(path_key.to_string()).or_default();
        if ann.label.trim().is_empty() {
            ann.label = match ann.tool {
                AnalysisAnnotationTool::Pin => format!("#{}", list.len() + 1),
                AnalysisAnnotationTool::Text => format!("Label {}", list.len() + 1),
                AnalysisAnnotationTool::Box => format!("Region {}", list.len() + 1),
                AnalysisAnnotationTool::Ellipse => format!("Ellipse {}", list.len() + 1),
                AnalysisAnnotationTool::Polygon => format!("Polygon {}", list.len() + 1),
                AnalysisAnnotationTool::Arrow => format!("Arrow {}", list.len() + 1),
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

    pub fn batch_remove(&mut self, path_key: &str, ids: &BTreeSet<u64>) -> usize {
        if ids.is_empty() {
            return 0;
        }
        if let Some(list) = self.by_path.get_mut(path_key) {
            let before = list.len();
            list.retain(|a| !ids.contains(&a.id));
            before.saturating_sub(list.len())
        } else {
            0
        }
    }

    pub fn toggle_visible(&mut self, path_key: &str, id: u64) {
        if let Some(list) = self.by_path.get_mut(path_key)
            && let Some(a) = list.iter_mut().find(|a| a.id == id)
        {
            a.visible = !a.visible;
        }
    }

    pub fn batch_set_visible(&mut self, path_key: &str, ids: &BTreeSet<u64>, visible: bool) {
        if let Some(list) = self.by_path.get_mut(path_key) {
            for a in list.iter_mut() {
                if ids.contains(&a.id) {
                    a.visible = visible;
                }
            }
        }
    }

    /// Rigid group translation of all selected annotations by `(dx, dy)` in normalized `[0..1]` space,
    /// clamping the entire group rigidly so relative offsets between selected layers never distort.
    pub fn translate_selected(&mut self, path_key: &str, ids: &BTreeSet<u64>, dx: f32, dy: f32) {
        let Some(list) = self.by_path.get_mut(path_key) else {
            return;
        };
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut any = false;
        for a in list.iter().filter(|a| ids.contains(&a.id)) {
            any = true;
            for x in [a.x0, a.x1] {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
            for y in [a.y0, a.y1] {
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
            if let Some(m) = a.curve_midpoint {
                min_x = min_x.min(m[0]);
                max_x = max_x.max(m[0]);
                min_y = min_y.min(m[1]);
                max_y = max_y.max(m[1]);
            }
            for pt in &a.polygon_points {
                min_x = min_x.min(pt[0]);
                max_x = max_x.max(pt[0]);
                min_y = min_y.min(pt[1]);
                max_y = max_y.max(pt[1]);
            }
        }
        if !any {
            return;
        }
        let clamped_dx = dx.clamp(-min_x, 1.0 - max_x);
        let clamped_dy = dy.clamp(-min_y, 1.0 - max_y);
        for a in list.iter_mut().filter(|a| ids.contains(&a.id)) {
            a.x0 += clamped_dx;
            a.x1 += clamped_dx;
            a.y0 += clamped_dy;
            a.y1 += clamped_dy;
            if let Some(ref mut m) = a.curve_midpoint {
                m[0] += clamped_dx;
                m[1] += clamped_dy;
            }
            for pt in &mut a.polygon_points {
                pt[0] += clamped_dx;
                pt[1] += clamped_dy;
            }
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
                a.tool.english_label(),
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

// =============================================================================
// Clone Detection (exact port of SwiftUI AnalysisPixelViewRenderer.renderForensicView)
// =============================================================================

/// Fast block-descriptor copy-move clone detector: extracts 8×8 luminance blocks as 16 2×2 cell
/// averages (step 4px), hashes 2 offset-quantized 8-cell signatures, confirms matches across all
/// 16 cells, and highlights translation clusters with >= 3 agreeing matches in translucent cyan.
pub fn render_clone_detection_bgra8(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = src.to_vec();
    if width < 8 || height < 8 {
        return out;
    }

    let mut luma = vec![0u8; width * height];
    for (dst, px) in luma.iter_mut().zip(src.chunks_exact(4)) {
        *dst = ((54u32 * px[2] as u32 + 183u32 * px[1] as u32 + 19u32 * px[0] as u32) >> 8) as u8;
    }

    #[derive(Clone, Copy)]
    struct Block {
        x: usize,
        y: usize,
        desc: [u8; 16],
    }

    let estimated = ((height - 8) / 4 + 1) * ((width - 8) / 4 + 1);
    let mut buckets: HashMap<u64, Vec<Block>> = HashMap::with_capacity(estimated.min(65_536));
    let mut groups: HashMap<i64, Vec<(Block, Block)>> = HashMap::new();
    let mut match_count = 0usize;
    let mut visited: HashSet<usize> = HashSet::with_capacity(64);
    const SIG_IDX: [usize; 8] = [0, 2, 5, 7, 8, 10, 13, 15];

    for y in (0..=height - 8).step_by(4) {
        for x in (0..=width - 8).step_by(4) {
            let mut desc = [0u8; 16];
            let mut min_v = 255u8;
            let mut max_v = 0u8;
            let mut lane = 0usize;
            for dy in (0..8).step_by(2) {
                let row0 = (y + dy) * width + x;
                let row1 = row0 + width;
                for dx in (0..8).step_by(2) {
                    let sum = luma[row0 + dx] as u32
                        + luma[row0 + dx + 1] as u32
                        + luma[row1 + dx] as u32
                        + luma[row1 + dx + 1] as u32;
                    let avg = (sum >> 2) as u8;
                    desc[lane] = avg;
                    min_v = min_v.min(avg);
                    max_v = max_v.max(avg);
                    lane += 1;
                }
            }
            if max_v.saturating_sub(min_v) < 24 {
                continue;
            }
            let block = Block { x, y, desc };
            visited.clear();

            for pass in 0u64..2 {
                let offset = if pass == 0 { 0u32 } else { 16u32 };
                let mut sig = 0u64;
                for &si in &SIG_IDX {
                    sig = (sig << 4) | (((desc[si] as u32 + offset) >> 5) as u64 & 0xF);
                }
                sig |= pass << 40;

                if let Some(cands) = buckets.get_mut(&sig) {
                    for &cand in cands.iter() {
                        if cand.x.abs_diff(x) < 16 && cand.y.abs_diff(y) < 16 {
                            continue;
                        }
                        if !visited.insert(cand.y * width + cand.x) {
                            continue;
                        }
                        let mut total_err = 0u32;
                        let mut matched = true;
                        for i in 0..16 {
                            let d = desc[i].abs_diff(cand.desc[i]) as u32;
                            if d > 24 {
                                matched = false;
                                break;
                            }
                            total_err += d;
                            if total_err > 160 {
                                matched = false;
                                break;
                            }
                        }
                        if !matched {
                            continue;
                        }
                        let disp = (y as i64 - cand.y as i64) * (width as i64 * 2 + 1)
                            + (x as i64 - cand.x as i64);
                        if match_count < 100_000 {
                            let entry = groups.entry(disp).or_default();
                            if entry.len() < 4096 {
                                match_count += 1;
                                entry.push((cand, block));
                            }
                        }
                    }
                    if cands.len() < 32 {
                        cands.push(block);
                    }
                } else {
                    buckets.insert(sig, vec![block]);
                }
            }
        }
    }

    for matches in groups.values().filter(|g| g.len() >= 3) {
        for &(b1, b2) in matches {
            for b in [b1, b2] {
                for dy in 0..8 {
                    let row = (b.y + dy) * width + b.x;
                    for dx in 0..8 {
                        let o = (row + dx) * 4;
                        // BGRA: highlight matched clone blocks in crisp cyan
                        out[o] = 180u8.saturating_add(src[o] >> 2);
                        out[o + 1] = 180u8.saturating_add(src[o + 1] >> 2);
                        out[o + 2] = src[o + 2] >> 1;
                        out[o + 3] = 255;
                    }
                }
            }
        }
    }

    out
}

// =============================================================================
// Solar Position & Shadow Azimuth Calculator (Meeus/NOAA v1)
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SolarPosition {
    pub azimuth_deg: f64,
    pub geometric_elevation_deg: f64,
    pub apparent_elevation_deg: f64,
}

impl SolarPosition {
    pub fn is_below_horizon(&self) -> bool {
        self.geometric_elevation_deg < 90.0 - APPARENT_HORIZON_ZENITH_DEG
    }

    pub fn expected_shadow_azimuth_deg(&self) -> f64 {
        normalized_degrees(self.azimuth_deg + 180.0)
    }

    /// Estimated shadow length (meters) cast by a vertical object of height `object_height_m` on level ground.
    pub fn expected_shadow_length_meters(&self, object_height_m: f64) -> Option<f64> {
        if !object_height_m.is_finite()
            || object_height_m <= 0.0
            || self.is_below_horizon()
            || self.apparent_elevation_deg <= 0.0
        {
            return None;
        }
        let len = object_height_m / (self.apparent_elevation_deg.to_radians()).tan();
        (len.is_finite() && len >= 0.0).then_some(len)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SolarEvent {
    pub timestamp_utc: i64,
    pub azimuth_deg: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SolarPolarCondition {
    PolarDay,
    PolarNight,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SolarDay {
    pub position: SolarPosition,
    pub sunrise: Option<SolarEvent>,
    pub solar_noon: SolarEvent,
    pub sunset: Option<SolarEvent>,
    pub polar_condition: Option<SolarPolarCondition>,
}

const SECONDS_PER_DAY: f64 = 86_400.0;
const JULIAN_DAY_UNIX_EPOCH: f64 = 2_440_587.5;
const APPARENT_HORIZON_ZENITH_DEG: f64 = 90.833;

fn normalized_degrees(v: f64) -> f64 {
    let r = v % 360.0;
    if r >= 0.0 { r } else { r + 360.0 }
}

fn positive_rem(v: f64, d: f64) -> f64 {
    let r = v % d;
    if r >= 0.0 { r } else { r + d }
}

fn julian_day_from_unix(unix_secs: f64) -> f64 {
    unix_secs / SECONDS_PER_DAY + JULIAN_DAY_UNIX_EPOCH
}

fn solar_parameters(unix_secs: f64) -> (f64, f64) {
    let jc = (julian_day_from_unix(unix_secs) - 2_451_545.0) / 36_525.0;
    let geom_mean_lon = normalized_degrees(280.46646 + jc * (36_000.76983 + jc * 0.0003032));
    let geom_mean_anom = 357.52911 + jc * (35_999.05029 - 0.0001537 * jc);
    let ecc = 0.016708634 - jc * (0.000042037 + 0.0000001267 * jc);
    let anom = geom_mean_anom.to_radians();
    let eq_center = anom.sin() * (1.914602 - jc * (0.004817 + 0.000014 * jc))
        + (2.0 * anom).sin() * (0.019993 - 0.000101 * jc)
        + (3.0 * anom).sin() * 0.000289;
    let true_lon = geom_mean_lon + eq_center;
    let omega = 125.04 - 1_934.136 * jc;
    let app_lon = true_lon - 0.00569 - 0.00478 * omega.to_radians().sin();
    let secs = 21.448 - jc * (46.815 + jc * (0.00059 - jc * 0.001813));
    let mean_obliq = 23.0 + (26.0 + secs / 60.0) / 60.0;
    let corr_obliq = mean_obliq + 0.00256 * omega.to_radians().cos();
    let obliq = corr_obliq.to_radians();
    let decl = (obliq.sin() * app_lon.to_radians().sin()).asin().to_degrees();
    let y = (obliq / 2.0).tan().powi(2);
    let lon_r = geom_mean_lon.to_radians();
    let eot = 4.0
        * (y * (2.0 * lon_r).sin()
            - 2.0 * ecc * anom.sin()
            + 4.0 * ecc * y * anom.sin() * (2.0 * lon_r).cos()
            - 0.5 * y * y * (4.0 * lon_r).sin()
            - 1.25 * ecc * ecc * (2.0 * anom).sin())
        .to_degrees();
    (eot, decl)
}

fn atmospheric_refraction_deg(elev: f64) -> f64 {
    if elev > 85.0 {
        return 0.0;
    }
    if elev > 5.0 {
        let t = elev.to_radians().tan();
        return (58.1 / t - 0.07 / t.powi(3) + 0.000086 / t.powi(5)) / 3600.0;
    }
    if elev > -0.575 {
        return (1735.0
            - 518.2 * elev
            + 103.4 * elev.powi(2)
            - 12.79 * elev.powi(3)
            + 0.711 * elev.powi(4))
            / 3600.0;
    }
    -20.774 / elev.to_radians().tan() / 3600.0
}

/// Instantaneous Meeus/NOAA v1 solar azimuth and elevation for a WGS-84 coordinate at UTC Unix seconds.
pub fn solar_position_at(unix_secs: f64, lat_deg: f64, lon_deg: f64) -> SolarPosition {
    let (eot, decl_deg) = solar_parameters(unix_secs);
    let utc_mins = positive_rem((julian_day_from_unix(unix_secs) + 0.5) * 1440.0, 1440.0);
    let true_solar_mins = positive_rem(utc_mins + eot + 4.0 * lon_deg, 1440.0);
    let mut ha_deg = true_solar_mins / 4.0 - 180.0;
    if ha_deg < -180.0 {
        ha_deg += 360.0;
    }
    let lat = lat_deg.to_radians();
    let decl = decl_deg.to_radians();
    let ha = ha_deg.to_radians();
    let cos_z = (lat.sin() * decl.sin() + lat.cos() * decl.cos() * ha.cos()).clamp(-1.0, 1.0);
    let geom_elev = 90.0 - cos_z.acos().to_degrees();
    let denom = ha.cos() * lat.sin() - decl.tan() * lat.cos();
    let az = if ha.sin().abs() < 1e-14 && denom.abs() < 1e-14 {
        if lat_deg >= 0.0 { 180.0 } else { 0.0 }
    } else {
        normalized_degrees(ha.sin().atan2(denom).to_degrees() + 180.0)
    };
    SolarPosition {
        azimuth_deg: az,
        geometric_elevation_deg: geom_elev,
        apparent_elevation_deg: geom_elev + atmospheric_refraction_deg(geom_elev),
    }
}

fn sunrise_hour_angle_deg(lat_deg: f64, decl_deg: f64) -> Option<f64> {
    let lat = lat_deg.to_radians();
    let decl = decl_deg.to_radians();
    let cos_ha = APPARENT_HORIZON_ZENITH_DEG.to_radians().cos() / (lat.cos() * decl.cos())
        - lat.tan() * decl.tan();
    (-1.0..=1.0).contains(&cos_ha).then(|| cos_ha.acos().to_degrees())
}

fn solve_solar_event(
    kind: u8, // 0=noon, 1=sunrise, 2=sunset
    civil_day_start_unix: f64,
    utc_offset_mins: i32,
    lat_deg: f64,
    lon_deg: f64,
) -> Option<SolarEvent> {
    let mut local_mins = positive_rem(720.0 - 4.0 * lon_deg + utc_offset_mins as f64, 1440.0);
    for _ in 0..12 {
        let cand = civil_day_start_unix + local_mins * 60.0;
        let (eot, decl) = solar_parameters(cand);
        let ha = match kind {
            0 => 0.0,
            1 => sunrise_hour_angle_deg(lat_deg, decl)?,
            _ => -sunrise_hour_angle_deg(lat_deg, decl)?,
        };
        let next = positive_rem(
            720.0 - 4.0 * (lon_deg + ha) - eot + utc_offset_mins as f64,
            1440.0,
        );
        let direct = (next - local_mins).abs();
        let dist = direct.min(1440.0 - direct);
        local_mins = next;
        if dist <= 0.0001 {
            let ts = civil_day_start_unix + local_mins * 60.0;
            let pos = solar_position_at(ts, lat_deg, lon_deg);
            return Some(SolarEvent {
                timestamp_utc: ts.round() as i64,
                azimuth_deg: pos.azimuth_deg,
            });
        }
    }
    None
}

/// Compute full civil-day solar geometry (position, sunrise, solar noon, sunset, polar condition).
pub fn calculate_solar_day(
    utc_timestamp_secs: i64,
    lat_deg: f64,
    lon_deg: f64,
    utc_offset_minutes: i32,
) -> Result<SolarDay> {
    if !lat_deg.is_finite()
        || !lon_deg.is_finite()
        || !(-90.0..=90.0).contains(&lat_deg)
        || !(-180.0..=180.0).contains(&lon_deg)
    {
        return Err(anyhow!("Invalid WGS-84 coordinate"));
    }
    if !(-14 * 60..=14 * 60).contains(&utc_offset_minutes) {
        return Err(anyhow!("UTC offset out of range (-14h..+14h)"));
    }
    let dt = Utc
        .timestamp_opt(utc_timestamp_secs, 0)
        .single()
        .ok_or_else(|| anyhow!("Invalid timestamp"))?;
    let local_shifted = dt + chrono::Duration::minutes(utc_offset_minutes as i64);
    let year = local_shifted.year();
    if !(1800..=2100).contains(&year) {
        return Err(anyhow!("Year {year} outside supported 1800..=2100 range"));
    }
    let day_start_local = NaiveDate::from_ymd_opt(year, local_shifted.month(), local_shifted.day())
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .ok_or_else(|| anyhow!("Invalid civil day"))?;
    let civil_day_start_unix =
        (day_start_local.and_utc().timestamp() - utc_offset_minutes as i64 * 60) as f64;

    let position = solar_position_at(utc_timestamp_secs as f64, lat_deg, lon_deg);
    let solar_noon = solve_solar_event(0, civil_day_start_unix, utc_offset_minutes, lat_deg, lon_deg)
        .ok_or_else(|| anyhow!("Solar noon did not converge"))?;

    let (_, noon_decl) = solar_parameters(solar_noon.timestamp_utc as f64);
    let lat_r = lat_deg.to_radians();
    let decl_r = noon_decl.to_radians();
    let cos_ha = APPARENT_HORIZON_ZENITH_DEG.to_radians().cos() / (lat_r.cos() * decl_r.cos())
        - lat_r.tan() * decl_r.tan();
    let polar_condition = if cos_ha > 1.0 {
        Some(SolarPolarCondition::PolarNight)
    } else if cos_ha < -1.0 {
        Some(SolarPolarCondition::PolarDay)
    } else {
        None
    };

    let (sunrise, sunset) = if polar_condition.is_none() {
        (
            solve_solar_event(1, civil_day_start_unix, utc_offset_minutes, lat_deg, lon_deg),
            solve_solar_event(2, civil_day_start_unix, utc_offset_minutes, lat_deg, lon_deg),
        )
    } else {
        (None, None)
    };

    Ok(SolarDay {
        position,
        sunrise,
        solar_noon,
        sunset,
        polar_condition,
    })
}

/// Parse EXIF (`YYYY:MM:DD HH:MM:SS`) or ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ` / `+02:00`) timestamp to UTC Unix seconds.
pub fn parse_exif_or_iso_timestamp_utc(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp());
    }
    for fmt in [
        "%Y:%m:%d %H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y:%m:%d %H:%M",
        "%Y-%m-%d",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(ndt.and_utc().timestamp());
        }
        if fmt == "%Y-%m-%d"
            && let Ok(d) = NaiveDate::parse_from_str(s, fmt)
            && let Some(ndt) = d.and_hms_opt(12, 0, 0)
        {
            return Some(ndt.and_utc().timestamp());
        }
    }
    None
}

// =============================================================================
// Portable `.analysis` Project Archive Export & Import
// =============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisProjectArchive {
    pub schema_version: u32,
    pub exported_at_utc: String,
    pub source_file_name: String,
    pub source_path: String,
    pub source_sha256: Option<String>,
    pub pixel_view_mode: AnalysisPixelViewMode,
    pub pixel_channel: AnalysisPixelChannel,
    pub sweep_center: u8,
    pub compare_source_path: Option<String>,
    pub annotations: Vec<AnalysisAnnotation>,
    pub compare_annotations: Vec<AnalysisAnnotation>,
    pub notes: Vec<String>,
    pub solar_day: Option<SolarDay>,
}

impl Default for AnalysisProjectArchive {
    fn default() -> Self {
        Self {
            schema_version: 1,
            exported_at_utc: Utc::now().to_rfc3339(),
            source_file_name: String::new(),
            source_path: String::new(),
            source_sha256: None,
            pixel_view_mode: AnalysisPixelViewMode::Normal,
            pixel_channel: AnalysisPixelChannel::Rgb,
            sweep_center: 128,
            compare_source_path: None,
            annotations: Vec::new(),
            compare_annotations: Vec::new(),
            notes: Vec::new(),
            solar_day: None,
        }
    }
}

pub fn export_analysis_archive(archive: &AnalysisProjectArchive, dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(archive)?;
    let tmp = dest.with_extension("analysis.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

pub fn import_analysis_archive(src: &Path) -> Result<AnalysisProjectArchive> {
    let raw = std::fs::read_to_string(src)?;
    let archive: AnalysisProjectArchive = serde_json::from_str(&raw)?;
    if archive.schema_version == 0 || archive.schema_version > 2 {
        return Err(anyhow!(
            "Unsupported .analysis archive schema version {}",
            archive.schema_version
        ));
    }
    Ok(archive)
}

// =============================================================================
// Annotation Region Close-Ups + Multi-Page Forensic PDF Report Renderer
// =============================================================================

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct AnnotationCloseUp {
    pub annotation_id: u64,
    pub label: String,
    pub tool: AnalysisAnnotationTool,
    pub color_hex: u32,
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub region_norm: [f32; 4],
}

/// Extract zoomed region crops for every visible Box/Ellipse annotation (used by Close-Ups inspector & PDF report).
pub fn extract_annotation_closeups(
    src_bgra: &[u8],
    w: u32,
    h: u32,
    annotations: &[AnalysisAnnotation],
) -> Vec<AnnotationCloseUp> {
    annotations
        .iter()
        .filter(|a| a.visible && a.tool.is_region())
        .map(|a| {
            let x0 = a.x0.min(a.x1).clamp(0.0, 1.0);
            let y0 = a.y0.min(a.y1).clamp(0.0, 1.0);
            let x1 = a.x0.max(a.x1).clamp(0.0, 1.0);
            let y1 = a.y0.max(a.y1).clamp(0.0, 1.0);
            // Expand slightly (+8% margin) so surrounding forensic context is visible
            let pad_x = ((x1 - x0) * 0.08).max(0.01);
            let pad_y = ((y1 - y0) * 0.08).max(0.01);
            let region = [
                (x0 - pad_x).clamp(0.0, 1.0),
                (y0 - pad_y).clamp(0.0, 1.0),
                (x1 + pad_x).clamp(0.0, 1.0),
                (y1 + pad_y).clamp(0.0, 1.0),
            ];
            let (bgra, cw, ch) = crop_bgra8_region(src_bgra, w, h, region);
            AnnotationCloseUp {
                annotation_id: a.id,
                label: a.label.clone(),
                tool: a.tool,
                color_hex: a.color_hex,
                bgra,
                width: cw,
                height: ch,
                region_norm: [x0, y0, x1, y1],
            }
        })
        .collect()
}

/// Rasterize visible annotations (boxes, ellipses, bendable Bézier arrows, pins, measures) onto a BGRA8 copy.
pub fn burn_annotations_onto_bgra8(
    src_bgra: &[u8],
    w: u32,
    h: u32,
    annotations: &[AnalysisAnnotation],
) -> Vec<u8> {
    let mut out = src_bgra.to_vec();
    let wi = w as i32;
    let hi = h as i32;
    if wi <= 0 || hi <= 0 || out.len() < (wi as usize * hi as usize * 4) {
        return out;
    }

    let put_thick = |buf: &mut [u8], x: i32, y: i32, r: i32, color_hex: u32| {
        let cr = ((color_hex >> 16) & 0xff) as u8;
        let cg = ((color_hex >> 8) & 0xff) as u8;
        let cb = (color_hex & 0xff) as u8;
        for dy in -r..=r {
            let py = y + dy;
            if py < 0 || py >= hi {
                continue;
            }
            for dx in -r..=r {
                let px = x + dx;
                if px < 0 || px >= wi {
                    continue;
                }
                let o = (py as usize * wi as usize + px as usize) * 4;
                buf[o] = cb;
                buf[o + 1] = cg;
                buf[o + 2] = cr;
                buf[o + 3] = 255;
            }
        }
    };

    let draw_segment = |buf: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32, thick: i32, col: u32| {
        let steps = ((x1 - x0).hypot(y1 - y0).ceil() as i32).max(1);
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let px = (x0 + (x1 - x0) * t).round() as i32;
            let py = (y0 + (y1 - y0) * t).round() as i32;
            put_thick(buf, px, py, thick, col);
        }
    };

    let stroke_r = ((w.max(h) as f32 / 500.0).round() as i32).clamp(1, 3);
    for a in annotations.iter().filter(|a| a.visible) {
        let x0 = a.x0 * w as f32;
        let y0 = a.y0 * h as f32;
        let x1 = a.x1 * w as f32;
        let y1 = a.y1 * h as f32;
        match a.tool {
            AnalysisAnnotationTool::Box => {
                let lx = x0.min(x1);
                let rx = x0.max(x1);
                let ty = y0.min(y1);
                let by = y0.max(y1);
                draw_segment(&mut out, lx, ty, rx, ty, stroke_r, a.color_hex);
                draw_segment(&mut out, rx, ty, rx, by, stroke_r, a.color_hex);
                draw_segment(&mut out, rx, by, lx, by, stroke_r, a.color_hex);
                draw_segment(&mut out, lx, by, lx, ty, stroke_r, a.color_hex);
            }
            AnalysisAnnotationTool::Ellipse => {
                let cx = (x0 + x1) * 0.5;
                let cy = (y0 + y1) * 0.5;
                let rx = ((x1 - x0) * 0.5).abs().max(2.0);
                let ry = ((y1 - y0) * 0.5).abs().max(2.0);
                let segs = 72;
                let mut prev = (cx + rx, cy);
                for i in 1..=segs {
                    let ang = (i as f32 / segs as f32) * std::f32::consts::TAU;
                    let cur = (cx + rx * ang.cos(), cy + ry * ang.sin());
                    draw_segment(&mut out, prev.0, prev.1, cur.0, cur.1, stroke_r, a.color_hex);
                    prev = cur;
                }
            }
            AnalysisAnnotationTool::Polygon => {
                if a.polygon_points.len() >= 2 {
                    for i in 0..a.polygon_points.len() {
                        let p0 = a.polygon_points[i];
                        let p1 = a.polygon_points[(i + 1) % a.polygon_points.len()];
                        draw_segment(
                            &mut out,
                            p0[0] * w as f32,
                            p0[1] * h as f32,
                            p1[0] * w as f32,
                            p1[1] * h as f32,
                            stroke_r,
                            a.color_hex,
                        );
                        put_thick(
                            &mut out,
                            (p0[0] * w as f32).round() as i32,
                            (p0[1] * h as f32).round() as i32,
                            stroke_r + 1,
                            a.color_hex,
                        );
                    }
                }
            }
            AnalysisAnnotationTool::Arrow => {
                let pts = a.sample_arrow_points(24);
                for win in pts.windows(2) {
                    draw_segment(
                        &mut out,
                        win[0][0] * w as f32,
                        win[0][1] * h as f32,
                        win[1][0] * w as f32,
                        win[1][1] * h as f32,
                        stroke_r,
                        a.color_hex,
                    );
                }
                if pts.len() >= 2 {
                    let tail = pts[pts.len() - 2];
                    let tip = pts[pts.len() - 1];
                    let tx = tip[0] * w as f32;
                    let ty = tip[1] * h as f32;
                    let dx = tx - tail[0] * w as f32;
                    let dy = ty - tail[1] * h as f32;
                    let ang = dy.atan2(dx);
                    let head_len = (w.max(h) as f32 * 0.022).clamp(10.0, 26.0);
                    for delta in [2.65f32, -2.65f32] {
                        let hx = tx + head_len * (ang + delta).cos();
                        let hy = ty + head_len * (ang + delta).sin();
                        draw_segment(&mut out, tx, ty, hx, hy, stroke_r, a.color_hex);
                    }
                }
            }
            AnalysisAnnotationTool::Measure => {
                draw_segment(&mut out, x0, y0, x1, y1, stroke_r, a.color_hex);
                put_thick(&mut out, x0.round() as i32, y0.round() as i32, stroke_r + 2, a.color_hex);
                put_thick(&mut out, x1.round() as i32, y1.round() as i32, stroke_r + 2, a.color_hex);
            }
            AnalysisAnnotationTool::Pin | AnalysisAnnotationTool::Select => {
                put_thick(&mut out, x0.round() as i32, y0.round() as i32, stroke_r + 4, a.color_hex);
            }
            AnalysisAnnotationTool::Text => {
                // High-contrast pill outline + anchor dot for Text annotations in Evidence exports
                let bw = ((a.label.chars().count().max(4) as f32) * 8.0 + 16.0).min(w as f32 * 0.45);
                let bh = 22.0_f32;
                let lx = x0.clamp(2.0, (w as f32 - bw - 2.0).max(2.0));
                let ty = y0.clamp(2.0, (h as f32 - bh - 2.0).max(2.0));
                draw_segment(&mut out, lx, ty, lx + bw, ty, stroke_r, a.color_hex);
                draw_segment(&mut out, lx + bw, ty, lx + bw, ty + bh, stroke_r, a.color_hex);
                draw_segment(&mut out, lx + bw, ty + bh, lx, ty + bh, stroke_r, a.color_hex);
                draw_segment(&mut out, lx, ty + bh, lx, ty, stroke_r, a.color_hex);
                put_thick(&mut out, lx.round() as i32, (ty + bh * 0.5).round() as i32, stroke_r + 2, a.color_hex);
            }
        }
    }
    out
}

/// Crisp integer nearest-neighbor upscaling for Analysis forensic inspection (eliminates GPU
/// bilinear smoothing when viewing pixel-level visualizations like ELA, Noise, or Clone Detection).
pub fn upscale_bgra8_nearest_neighbor(
    src: &[u8],
    w: u32,
    h: u32,
    target_long_edge: u32,
) -> (u32, u32, Vec<u8>) {
    let long = w.max(h);
    if w == 0 || h == 0 || long >= target_long_edge || src.len() < (w as usize * h as usize * 4) {
        return (w, h, src.to_vec());
    }
    let factor = (target_long_edge / long).clamp(1, 6);
    if factor <= 1 {
        return (w, h, src.to_vec());
    }
    let out_w = w * factor;
    let out_h = h * factor;
    let mut out = vec![0u8; out_w as usize * out_h as usize * 4];
    let f = factor as usize;
    let sw = w as usize;
    let sh = h as usize;
    let ow = out_w as usize;
    for sy in 0..sh {
        let src_row = sy * sw * 4;
        for sx in 0..sw {
            let so = src_row + sx * 4;
            let px = [src[so], src[so + 1], src[so + 2], src[so + 3]];
            let dst_x0 = sx * f;
            for dy in 0..f {
                let dst_row = (sy * f + dy) * ow * 4;
                for dx in 0..f {
                    let d = dst_row + (dst_x0 + dx) * 4;
                    out[d..d + 4].copy_from_slice(&px);
                }
            }
        }
    }
    (out_w, out_h, out)
}

/// Export a standalone Annotated Evidence JPEG with all visible analysis annotations burned in
/// (matching SwiftUI's `AnalysisEvidenceJPEGRenderer`).
pub fn render_analysis_evidence_jpeg(
    src_bgra: &[u8],
    w: u32,
    h: u32,
    annotations: &[AnalysisAnnotation],
    quality: u8,
) -> anyhow::Result<Vec<u8>> {
    if w == 0 || h == 0 || src_bgra.len() < (w as usize * h as usize * 4) {
        return Err(anyhow!("Source image buffer is empty or truncated"));
    }
    let burned = burn_annotations_onto_bgra8(src_bgra, w, h, annotations);
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    for px in burned.chunks_exact(4) {
        rgb.push(px[2]);
        rgb.push(px[1]);
        rgb.push(px[0]);
    }
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(60, 100));
    enc.encode(&rgb, w, h, image::ExtendedColorType::Rgb8)?;
    Ok(out)
}

#[derive(Debug, Clone, Copy)]
pub struct AnalysisPdfReportOptions {
    pub page_format: PdfPageFormat,
    pub include_region_closeups: bool,
    pub closeup_columns: usize, // 1 or 2
}

impl Default for AnalysisPdfReportOptions {
    fn default() -> Self {
        Self {
            page_format: PdfPageFormat::A4,
            include_region_closeups: true,
            closeup_columns: 2,
        }
    }
}

/// Render a deterministic, multi-page forensic PDF report (matching SwiftUI `AnalysisPDFReportRenderer`)
/// including annotated source image, evidence findings, annotated region close-ups, solar/shadow
/// geometry, and investigation notes.
#[allow(clippy::too_many_arguments)]
pub fn render_analysis_pdf_report(
    file_name: &str,
    path: &Path,
    src_bgra: Option<(&[u8], u32, u32)>,
    findings: &[EvidenceFinding],
    annotations: &[AnalysisAnnotation],
    notes: &[String],
    solar_day: Option<&SolarDay>,
    options: AnalysisPdfReportOptions,
) -> Result<Vec<u8>> {
    let mut doc = PdfDocument::new(
        format!("Forensic Analysis Report — {file_name}"),
        "Aagedal Photo Agent",
        "Aagedal Photo Agent Rust",
    );
    let margin = 44.0f32;
    let ink = (0.10, 0.12, 0.15);
    let subtle = (0.38, 0.41, 0.46);
    let hairline = (0.82, 0.84, 0.87);
    let panel = (0.95, 0.96, 0.97);
    let accent = (0.07, 0.42, 0.65);

    let mut page = doc.add_page(options.page_format);
    let (pw, ph) = doc.page_size(page);
    let content_w = pw - margin * 2.0;
    let mut y = ph - margin;

    // Header Banner
    doc.fill_rounded_rect(page, margin, y - 48.0, content_w, 48.0, 6.0, panel);
    doc.draw_text(
        page,
        &format!("Forensic Analysis Report — {file_name}"),
        margin + 12.0,
        y - 20.0,
        PdfFont::Bold,
        15.0,
        ink,
    );
    doc.draw_text(
        page,
        &format!(
            "Generated {} UTC  ·  {}",
            Utc::now().format("%Y-%m-%d %H:%M"),
            path.display()
        ),
        margin + 12.0,
        y - 38.0,
        PdfFont::Regular,
        8.5,
        subtle,
    );
    y -= 62.0;

    // Annotated Source Photo
    if let Some((bgra, w, h)) = src_bgra {
        let burned = burn_annotations_onto_bgra8(bgra, w, h, annotations);
        if let Ok(img_id) = doc.embed_bgra_image(&burned, w, h, 86) {
            let box_h = 260.0f32;
            doc.fill_rect(page, margin, y - box_h, content_w, box_h, (0.08, 0.08, 0.10));
            doc.draw_image_contain(page, img_id, margin + 4.0, y - box_h + 4.0, content_w - 8.0, box_h - 8.0);
            doc.stroke_rect(page, margin, y - box_h, content_w, box_h, 0.6, hairline);
            y -= box_h + 16.0;
        }
    }

    // Evidence Findings Table
    doc.draw_text(page, "Evidence Findings", margin, y, PdfFont::Bold, 11.5, accent);
    y -= 6.0;
    doc.draw_line(page, margin, y, margin + content_w, y, 0.7, hairline);
    y -= 14.0;
    for f in findings {
        if y < margin + 44.0 {
            page = doc.add_page(options.page_format);
            y = ph - margin;
        }
        let (badge, col) = match f.severity {
            EvidenceSeverity::Ok => ("[OK]", (0.10, 0.52, 0.24)),
            EvidenceSeverity::Warning => ("[WARN]", (0.76, 0.34, 0.06)),
            EvidenceSeverity::Info => ("[INFO]", (0.20, 0.38, 0.62)),
        };
        doc.draw_text(page, badge, margin, y, PdfFont::Bold, 8.5, col);
        doc.draw_text(page, &f.title, margin + 42.0, y, PdfFont::Bold, 9.0, ink);
        let detail_lines = wrap_text(&f.detail, 66);
        for (li, line) in detail_lines.iter().enumerate() {
            doc.draw_text(
                page,
                line,
                margin + 132.0,
                y - li as f32 * 11.5,
                PdfFont::Regular,
                8.8,
                subtle,
            );
        }
        y -= (detail_lines.len().max(1) as f32) * 11.5 + 4.0;
    }

    // Solar Position & Shadow Azimuth Telemetry
    if let Some(solar) = solar_day {
        if y < margin + 84.0 {
            page = doc.add_page(options.page_format);
            y = ph - margin;
        }
        y -= 6.0;
        doc.draw_text(
            page,
            "Solar Position & Shadow Azimuth (Meeus/NOAA v1)",
            margin,
            y,
            PdfFont::Bold,
            11.0,
            accent,
        );
        y -= 14.0;
        let sun_line = format!(
            "Sun Azimuth: {:.1}°  ·  Apparent Elevation: {:.1}°  ·  Expected Shadow Azimuth: {:.1}°",
            solar.position.azimuth_deg,
            solar.position.apparent_elevation_deg,
            solar.position.expected_shadow_azimuth_deg(),
        );
        doc.draw_text(page, &sun_line, margin, y, PdfFont::Regular, 9.0, ink);
        y -= 13.0;
        let extra_line = if let Some(len) = solar.position.expected_shadow_length_meters(1.0) {
            format!("Shadow Length Ratio: {:.2} m per 1.0 m vertical object", len)
        } else {
            "Sun below refracted horizon — no direct solar shadow expected".to_string()
        };
        doc.draw_text(page, &extra_line, margin, y, PdfFont::Regular, 8.8, subtle);
        y -= 16.0;
    }

    // Annotated Region Close-Ups (1- or 2-column grid on dedicated section/page)
    if options.include_region_closeups
        && let Some((bgra, w, h)) = src_bgra
    {
        let closeups = extract_annotation_closeups(bgra, w, h, annotations);
        if !closeups.is_empty() {
            if y < margin + 200.0 {
                page = doc.add_page(options.page_format);
                y = ph - margin;
            } else {
                y -= 8.0;
            }
            doc.draw_text(
                page,
                &format!("Annotated Region Close-Ups ({})", closeups.len()),
                margin,
                y,
                PdfFont::Bold,
                11.5,
                accent,
            );
            y -= 8.0;
            doc.draw_line(page, margin, y, margin + content_w, y, 0.7, hairline);
            y -= 12.0;

            let cols = options.closeup_columns.clamp(1, 2);
            let gutter = 14.0f32;
            let card_w = (content_w - gutter * (cols as f32 - 1.0)) / cols as f32;
            let card_img_h = if cols == 1 { 210.0 } else { 145.0 };
            let card_h = card_img_h + 32.0;

            for chunk in closeups.chunks(cols) {
                if y - card_h < margin + 20.0 {
                    page = doc.add_page(options.page_format);
                    y = ph - margin;
                }
                for (ci, cu) in chunk.iter().enumerate() {
                    let cx = margin + ci as f32 * (card_w + gutter);
                    let card_bottom = y - card_h;
                    doc.fill_rounded_rect(page, cx, card_bottom, card_w, card_h, 5.0, panel);
                    doc.stroke_rect(page, cx, card_bottom, card_w, card_h, 0.6, hairline);
                    if let Ok(img_id) = doc.embed_bgra_image(&cu.bgra, cu.width, cu.height, 88) {
                        doc.draw_image_contain(
                            page,
                            img_id,
                            cx + 6.0,
                            card_bottom + 26.0,
                            card_w - 12.0,
                            card_img_h - 6.0,
                        );
                    }
                    doc.draw_text(
                        page,
                        &format!("{} ({}×{} px)", cu.label, cu.width, cu.height),
                        cx + 8.0,
                        card_bottom + 12.0,
                        PdfFont::Bold,
                        8.5,
                        ink,
                    );
                    doc.draw_text(
                        page,
                        &format!(
                            "Norm ({:.2},{:.2})–({:.2},{:.2})",
                            cu.region_norm[0], cu.region_norm[1], cu.region_norm[2], cu.region_norm[3]
                        ),
                        cx + 8.0,
                        card_bottom + 3.0,
                        PdfFont::Regular,
                        7.5,
                        subtle,
                    );
                }
                y -= card_h + 12.0;
            }
        }
    }

    // Investigation Notes
    if !notes.is_empty() {
        if y < margin + 70.0 {
            page = doc.add_page(options.page_format);
            y = ph - margin;
        } else {
            y -= 8.0;
        }
        doc.draw_text(page, "Investigation Notes", margin, y, PdfFont::Bold, 11.5, accent);
        y -= 6.0;
        doc.draw_line(page, margin, y, margin + content_w, y, 0.7, hairline);
        y -= 14.0;
        for (i, n) in notes.iter().enumerate() {
            for line in wrap_text(&format!("{}. {}", i + 1, n), 88) {
                if y < margin + 24.0 {
                    page = doc.add_page(options.page_format);
                    y = ph - margin;
                }
                doc.draw_text(page, &line, margin, y, PdfFont::Regular, 9.0, ink);
                y -= 12.5;
            }
        }
    }

    Ok(doc.to_bytes())
}

/// Sample screen-space points along a compass azimuth ray (`0°` = North/up, `90°` = East/right,
/// `180°` = South/down, `270°` = West/left) from `origin` out to `radius_px`.
pub fn compute_azimuth_ray_points(
    origin: (f32, f32),
    azimuth_deg: f64,
    radius_px: f32,
    steps: usize,
) -> Vec<(f32, f32)> {
    let n = steps.max(1);
    let rad = azimuth_deg.to_radians();
    let dx = rad.sin() as f32;
    let dy = -rad.cos() as f32;
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            (origin.0 + dx * radius_px * t, origin.1 + dy * radius_px * t)
        })
        .collect()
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

    #[test]
    fn clone_detection_highlights_copied_textured_region() {
        let w = 64usize;
        let h = 64usize;
        let mut buf = vec![0u8; w * h * 4];
        // Neutral background
        for px in buf.chunks_exact_mut(4) {
            px[0] = 60;
            px[1] = 60;
            px[2] = 60;
            px[3] = 255;
        }
        // Paint a high-contrast textured 20x20 pattern at (4, 4) and clone it to (36, 36)
        for dy in 0..20 {
            for dx in 0..20 {
                let v = (((dx * 37 + dy * 53) % 255) as u8).max(10);
                for (ox, oy) in [(4, 4), (36, 36)] {
                    let o = ((oy + dy) * w + (ox + dx)) * 4;
                    buf[o] = v;
                    buf[o + 1] = v;
                    buf[o + 2] = v;
                    buf[o + 3] = 255;
                }
            }
        }
        let out = render_clone_detection_bgra8(&buf, w, h);
        // Cloned blocks get cyan tint (G and B lifted >= 180, R halved)
        let mut highlighted = 0usize;
        for (o_px, s_px) in out.chunks_exact(4).zip(buf.chunks_exact(4)) {
            if o_px[0] != s_px[0] || o_px[1] != s_px[1] || o_px[2] != s_px[2] {
                highlighted += 1;
            }
        }
        assert!(highlighted >= 128, "expected cloned region blocks to be highlighted, got {highlighted}");
    }

    #[test]
    fn solar_position_calculator_matches_known_noaa_geometry() {
        // Oslo (59.9139°N, 10.7522°E) at summer solstice solar noon: ~11:17 UTC (13:17 CEST)
        let ts = parse_exif_or_iso_timestamp_utc("2026:06:21 11:17:00").unwrap();
        let day = calculate_solar_day(ts, 59.9139, 10.7522, 120).unwrap();
        assert!(day.polar_condition.is_none());
        assert!(day.sunrise.is_some() && day.sunset.is_some());
        // Solar elevation at Oslo summer solstice noon should be ~53.5° (90 - 59.91 + 23.44)
        assert!((day.position.geometric_elevation_deg - 53.5).abs() < 1.5);
        // Azimuth due south (~180°), shadow pointing due north (~0°/360°)
        assert!(
            (day.position.azimuth_deg - 180.0).abs() < 3.0,
            "expected ~180°, got {}",
            day.position.azimuth_deg
        );
        let shadow_len = day.position.expected_shadow_length_meters(1.8).unwrap();
        assert!(shadow_len > 1.0 && shadow_len < 1.6);

        // Tromsø (69.65°N, 18.96°E) on June 21: Polar Day!
        let polar_day = calculate_solar_day(ts, 69.65, 18.96, 120).unwrap();
        assert_eq!(polar_day.polar_condition, Some(SolarPolarCondition::PolarDay));
        assert!(polar_day.sunrise.is_none() && polar_day.sunset.is_none());

        // Tromsø on Dec 21: Polar Night!
        let winter_ts = parse_exif_or_iso_timestamp_utc("2026-12-21T11:00:00Z").unwrap();
        let polar_night = calculate_solar_day(winter_ts, 69.65, 18.96, 60).unwrap();
        assert_eq!(polar_night.polar_condition, Some(SolarPolarCondition::PolarNight));
    }

    #[test]
    fn bezier_arrows_group_move_archive_and_pdf_report_work() {
        let mut store = AnalysisAnnotationsStore::default();
        let key = "/tmp/evidence.jpg";
        let id_arrow = store.add(
            key,
            AnalysisAnnotation {
                tool: AnalysisAnnotationTool::Arrow,
                x0: 0.1,
                y0: 0.5,
                x1: 0.9,
                y1: 0.5,
                curve_midpoint: Some([0.5, 0.25]),
                label: "Shadow dir".into(),
                color_hex: 0x38bdf8,
                visible: true,
                ..Default::default()
            },
        );
        let id_box = store.add(
            key,
            AnalysisAnnotation {
                tool: AnalysisAnnotationTool::Box,
                x0: 0.2,
                y0: 0.2,
                x1: 0.5,
                y1: 0.5,
                label: "Region A".into(),
                color_hex: 0xf59e0b,
                visible: true,
                ..Default::default()
            },
        );
        // Midpoint at t=0.5 must pass directly through curve_midpoint
        let pts = store.by_path[key][0].sample_arrow_points(8);
        assert!((pts[4][0] - 0.5).abs() < 1e-4);
        assert!((pts[4][1] - 0.25).abs() < 1e-4);

        // Rigid group move shifts both annotations identically
        let sel: BTreeSet<u64> = [id_arrow, id_box].into_iter().collect();
        store.translate_selected(key, &sel, 0.05, 0.05);
        assert!((store.by_path[key][0].x0 - 0.15).abs() < 1e-4);
        assert!((store.by_path[key][0].curve_midpoint.unwrap()[1] - 0.30).abs() < 1e-4);
        assert!((store.by_path[key][1].x0 - 0.25).abs() < 1e-4);

        // .analysis archive round-trip
        let tmp_dir = std::env::temp_dir().join("apa_analysis_archive_test");
        let archive_path = tmp_dir.join("case.analysis");
        let archive = AnalysisProjectArchive {
            source_file_name: "evidence.jpg".into(),
            source_path: key.into(),
            annotations: store.by_path[key].clone(),
            notes: vec!["Confirmed shadow azimuth".into()],
            ..Default::default()
        };
        export_analysis_archive(&archive, &archive_path).unwrap();
        let loaded = import_analysis_archive(&archive_path).unwrap();
        assert_eq!(loaded.annotations.len(), 2);
        assert_eq!(loaded.notes.len(), 1);
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // Multi-page annotated PDF report with region close-ups
        let bgra = vec![140u8; 64 * 64 * 4];
        let findings = vec![EvidenceFinding {
            title: "C2PA".into(),
            detail: "Verified".into(),
            tooltip: None,
            severity: EvidenceSeverity::Ok,
        }];
        let pdf = render_analysis_pdf_report(
            "evidence.jpg",
            Path::new(key),
            Some((&bgra, 64, 64)),
            &findings,
            &store.by_path[key],
            &["Shadow azimuth consistent".into()],
            None,
            AnalysisPdfReportOptions::default(),
        )
        .unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(String::from_utf8_lossy(&pdf).contains("Annotated Region Close-Ups"));
    }

    #[test]
    fn polygon_annotation_and_map_azimuth_rays_work() {
        let mut store = AnalysisAnnotationsStore::default();
        let key = "/tmp/osint.jpg";
        let pid = store.add(
            key,
            AnalysisAnnotation {
                tool: AnalysisAnnotationTool::Polygon,
                polygon_points: vec![[0.2, 0.2], [0.6, 0.2], [0.5, 0.7], [0.15, 0.5]],
                color_hex: 0x10b981,
                ..Default::default()
            },
        );
        let ann = &store.by_path[key][0];
        assert_eq!(ann.label, "Polygon 1");
        assert!((ann.x0 - 0.15).abs() < 1e-4);
        assert!((ann.x1 - 0.6).abs() < 1e-4);
        assert!((ann.y0 - 0.2).abs() < 1e-4);
        assert!((ann.y1 - 0.7).abs() < 1e-4);

        let sel: BTreeSet<u64> = [pid].into_iter().collect();
        store.translate_selected(key, &sel, 0.1, 0.05);
        assert!((store.by_path[key][0].polygon_points[0][0] - 0.3).abs() < 1e-4);
        assert!((store.by_path[key][0].polygon_points[0][1] - 0.25).abs() < 1e-4);

        // Burn polygon onto BGRA8 image
        let bgra = vec![20u8; 64 * 64 * 4];
        let burned = burn_annotations_onto_bgra8(&bgra, 64, 64, &store.by_path[key]);
        assert_ne!(burned, bgra);

        // Azimuth ray compass convention: 0° = North (0, -R), 90° = East (+R, 0), 180° = South (0, +R)
        let north = compute_azimuth_ray_points((100.0, 100.0), 0.0, 50.0, 4);
        assert!((north[4].0 - 100.0).abs() < 1e-3 && (north[4].1 - 50.0).abs() < 1e-3);
        let east = compute_azimuth_ray_points((100.0, 100.0), 90.0, 50.0, 4);
        assert!((east[4].0 - 150.0).abs() < 1e-3 && (east[4].1 - 100.0).abs() < 1e-3);
        let south = compute_azimuth_ray_points((100.0, 100.0), 180.0, 50.0, 4);
        assert!((south[4].0 - 100.0).abs() < 1e-3 && (south[4].1 - 150.0).abs() < 1e-3);

        // Nearest-neighbor upscaling duplicates pixels crisply without blending
        let mut tiny = vec![0u8; 4 * 4 * 4];
        tiny[0..4].copy_from_slice(&[10, 20, 250, 255]);
        let (uw, uh, up) = upscale_bgra8_nearest_neighbor(&tiny, 4, 4, 16);
        assert_eq!((uw, uh), (16, 16));
        assert_eq!(&up[0..4], &[10, 20, 250, 255]);
        assert_eq!(&up[12..16], &[10, 20, 250, 255]); // (3, 0) in 4x block still exact source pixel

        // Standalone Evidence JPEG with Text pill annotation encodes valid SOI..EOI JPEG
        let mut text_ann = AnalysisAnnotation::default();
        text_ann.tool = AnalysisAnnotationTool::Text;
        text_ann.label = "Vehicle A".to_string();
        text_ann.x0 = 0.25;
        text_ann.y0 = 0.25;
        let jpg = render_analysis_evidence_jpeg(&bgra, 64, 64, &[text_ann], 92).unwrap();
        assert!(jpg.len() > 200);
        assert_eq!(&jpg[0..2], &[0xff, 0xd8], "Evidence JPEG must start with SOI marker");
    }
}
