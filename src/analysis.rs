use crate::geo::{
    LocationVerificationStatus, ReverseGeocodeResult, format_dms, verify_iptc_against_geocode,
};
use crate::metadata::{PhotoMetadata, TechnicalMeta};
use crate::templates::app_config_dir;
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

    // Step 1: Channel isolation into an RGB working buffer
    let mut chan_buf = vec![0u8; expected];
    for i in (0..expected).step_by(4) {
        let b = src_bgra[i];
        let g = src_bgra[i + 1];
        let r = src_bgra[i + 2];
        let (ob, og, or) = match channel {
            AnalysisPixelChannel::Rgb => (b, g, r),
            AnalysisPixelChannel::Red => (r, r, r),
            AnalysisPixelChannel::Green => (g, g, g),
            AnalysisPixelChannel::Blue => (b, b, b),
            AnalysisPixelChannel::Luma => {
                let y = ((54u32 * r as u32 + 183u32 * g as u32 + 19u32 * b as u32) >> 8) as u8;
                (y, y, y)
            }
        };
        chan_buf[i] = ob;
        chan_buf[i + 1] = og;
        chan_buf[i + 2] = or;
        chan_buf[i + 3] = 255;
    }

    match view_mode {
        AnalysisPixelViewMode::Normal => chan_buf,
        AnalysisPixelViewMode::ErrorLevel => {
            // Fast 8x8 DCT-block boundary & local recompression residual amplification
            let mut out = vec![0u8; expected];
            for y in 0..height {
                for x in 0..width {
                    let bx = (x / 8) * 8;
                    let by = (y / 8) * 8;
                    let cx = (bx + 4).min(width - 1);
                    let cy = (by + 4).min(height - 1);
                    let idx = (y * width + x) * 4;
                    let cidx = (cy * width + cx) * 4;
                    let db = (chan_buf[idx] as i32 - chan_buf[cidx] as i32).abs();
                    let dg = (chan_buf[idx + 1] as i32 - chan_buf[cidx + 1] as i32).abs();
                    let dr = (chan_buf[idx + 2] as i32 - chan_buf[cidx + 2] as i32).abs();
                    // Amplify residual by 6x so subtle local compression differences pop
                    out[idx] = (db * 6).min(255) as u8;
                    out[idx + 1] = (dg * 6).min(255) as u8;
                    out[idx + 2] = (dr * 6).min(255) as u8;
                    out[idx + 3] = 255;
                }
            }
            out
        }
        AnalysisPixelViewMode::EdgeSobel => {
            let mut out = vec![0u8; expected];
            let luma_at = |xx: usize, yy: usize| -> i32 {
                let idx = (yy * width + xx) * 4;
                (54 * chan_buf[idx + 2] as i32
                    + 183 * chan_buf[idx + 1] as i32
                    + 19 * chan_buf[idx] as i32)
                    >> 8
            };
            for y in 1..height.saturating_sub(1) {
                for x in 1..width.saturating_sub(1) {
                    let tl = luma_at(x - 1, y - 1);
                    let tc = luma_at(x, y - 1);
                    let tr = luma_at(x + 1, y - 1);
                    let ml = luma_at(x - 1, y);
                    let mr = luma_at(x + 1, y);
                    let bl = luma_at(x - 1, y + 1);
                    let bc = luma_at(x, y + 1);
                    let br = luma_at(x + 1, y + 1);
                    let gx = -tl + tr - 2 * ml + 2 * mr - bl + br;
                    let gy = -tl - 2 * tc - tr + bl + 2 * bc + br;
                    let mag = (((gx * gx + gy * gy) as f32).sqrt() * 0.85).min(255.0) as u8;
                    let idx = (y * width + x) * 4;
                    out[idx] = mag;
                    out[idx + 1] = mag;
                    out[idx + 2] = mag;
                    out[idx + 3] = 255;
                }
            }
            out
        }
        AnalysisPixelViewMode::NoiseResidual => {
            // High-pass 3x3 local-mean subtraction amplified for sensor noise / splice inspection
            let mut out = vec![0u8; expected];
            for y in 1..height.saturating_sub(1) {
                for x in 1..width.saturating_sub(1) {
                    let idx = (y * width + x) * 4;
                    for c in 0..3 {
                        let mut sum = 0i32;
                        for dy in -1i32..=1 {
                            for dx in -1i32..=1 {
                                let nidx =
                                    ((y as i32 + dy) as usize * width + (x as i32 + dx) as usize)
                                        * 4
                                        + c;
                                sum += chan_buf[nidx] as i32;
                            }
                        }
                        let mean = sum / 9;
                        let diff = (chan_buf[idx + c] as i32 - mean) * 8 + 128;
                        out[idx + c] = diff.clamp(0, 255) as u8;
                    }
                    out[idx + 3] = 255;
                }
            }
            out
        }
        AnalysisPixelViewMode::LevelSweep => {
            // Narrow 32-level luminance window centered on `sweep_center`
            let mut out = vec![0u8; expected];
            let lo = sweep_center as i32 - 20;
            for i in (0..expected).step_by(4) {
                for c in 0..3 {
                    let v = chan_buf[i + c] as i32;
                    let mapped = ((v - lo) * 255 / 40).clamp(0, 255) as u8;
                    out[i + c] = mapped;
                }
                out[i + 3] = 255;
            }
            out
        }
        AnalysisPixelViewMode::FalseColor => {
            // Broadcast IRE false-color luminance exposure map
            let mut out = vec![0u8; expected];
            for i in (0..expected).step_by(4) {
                let b = chan_buf[i] as u32;
                let g = chan_buf[i + 1] as u32;
                let r = chan_buf[i + 2] as u32;
                let luma = ((54 * r + 183 * g + 19 * b) >> 8) as u8;
                let (cr, cg, cb) = match luma {
                    0..=12 => (120, 40, 210),     // Crushed blacks (purple)
                    13..=36 => (35, 95, 225),     // Deep shadows (blue)
                    37..=76 => (40, 175, 195),    // Shadows (cyan)
                    77..=118 => (65, 180, 95),    // Mid-low / 18% gray (green)
                    119..=158 => (145, 145, 152), // Neutral midtones (gray)
                    159..=196 => (225, 165, 195), // Skin highlights (pink)
                    197..=232 => (240, 210, 55),  // Bright highlights (yellow)
                    _ => (235, 55, 55),           // Clipped highlights (red)
                };
                out[i] = cb;
                out[i + 1] = cg;
                out[i + 2] = cr;
                out[i + 3] = 255;
            }
            out
        }
    }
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
}
