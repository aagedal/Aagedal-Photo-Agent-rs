use crate::decoder::PhotoDecoder;
use crate::edits::EditSettings;
use crate::metadata::{PhotoMetadata, TechnicalMeta};
use crate::rename::sanitize_filename_stem;
use crate::templates::{
    VariableContext, app_config_dir, resolve_metadata_in_place, resolve_variables,
};
use anyhow::{Context, Result, anyhow};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, RgbImage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportFormat {
    #[default]
    Jpeg,
    Png,
    Tiff,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 3] = [Self::Jpeg, Self::Png, Self::Tiff];

    pub fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Tiff => "TIFF",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Tiff => "tif",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportMetadataPolicy {
    /// Embed full IPTC + XMP with resolved `{variables}`.
    #[default]
    FullIptcXmp,
    /// Embed only Copyright, Creator, Credit, and Rights Usage Terms.
    CopyrightOnly,
    /// Export clean pixels with no embedded IPTC/XMP metadata.
    StripAll,
}

impl ExportMetadataPolicy {
    pub const ALL: [ExportMetadataPolicy; 3] =
        [Self::FullIptcXmp, Self::CopyrightOnly, Self::StripAll];

    pub fn label(self) -> &'static str {
        match self {
            Self::FullIptcXmp => "Full IPTC+XMP",
            Self::CopyrightOnly => "Copyright Only",
            Self::StripAll => "Strip All",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WatermarkPosition {
    #[default]
    BottomRight,
    BottomLeft,
    Center,
}

impl WatermarkPosition {
    pub const ALL: [WatermarkPosition; 3] = [Self::BottomRight, Self::BottomLeft, Self::Center];

    pub fn label(self) -> &'static str {
        match self {
            Self::BottomRight => "Bottom-Right",
            Self::BottomLeft => "Bottom-Left",
            Self::Center => "Center",
        }
    }
}

/// Export configuration preset saved in `export_presets.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportPreset {
    pub name: String,
    pub format: ExportFormat,
    pub jpeg_quality: u8, // 60..=100
    /// Optional maximum long-edge pixel dimension (`None` = Original resolution).
    pub max_long_edge: Option<u32>,
    pub filename_pattern: String,
    pub metadata_policy: ExportMetadataPolicy,
    pub watermark_enabled: bool,
    pub watermark_text: String,
    pub watermark_position: WatermarkPosition,
    pub watermark_opacity: f32, // 0.15..=1.0
    pub check_required_fields: bool,
}

impl Default for ExportPreset {
    fn default() -> Self {
        Self {
            name: "Wire Agency JPEG".to_string(),
            format: ExportFormat::Jpeg,
            jpeg_quality: 90,
            max_long_edge: Some(3000),
            filename_pattern: "{dateCaptured:YYYYMMDD}_{filenameNoExt}".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            watermark_enabled: false,
            watermark_text: "© {year} {creator}".to_string(),
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.65,
            check_required_fields: true,
        }
    }
}

pub const RESIZE_OPTIONS: &[Option<u32>] = &[
    None,
    Some(4096),
    Some(3000),
    Some(2048),
    Some(1600),
    Some(1200),
];

pub fn resize_label(max_edge: Option<u32>) -> String {
    match max_edge {
        None => "Original".to_string(),
        Some(px) => format!("{px} px"),
    }
}

/// Summary of missing editorial IPTC fields detected before export/delivery.
#[derive(Debug, Clone, Default)]
pub struct RequiredFieldsReport {
    pub checked_count: usize,
    pub missing_headline: usize,
    pub missing_description: usize,
    pub missing_creator: usize,
    pub missing_copyright: usize,
}

impl RequiredFieldsReport {
    pub fn has_warnings(&self) -> bool {
        self.missing_headline > 0
            || self.missing_description > 0
            || self.missing_creator > 0
            || self.missing_copyright > 0
    }

    pub fn summary_line(&self) -> String {
        let mut parts = Vec::new();
        if self.missing_headline > 0 {
            parts.push(format!("{} missing Headline", self.missing_headline));
        }
        if self.missing_description > 0 {
            parts.push(format!("{} missing Caption", self.missing_description));
        }
        if self.missing_creator > 0 {
            parts.push(format!("{} missing Creator", self.missing_creator));
        }
        if self.missing_copyright > 0 {
            parts.push(format!("{} missing Copyright", self.missing_copyright));
        }
        parts.join(" • ")
    }
}

/// Check standard newsroom required IPTC fields across a selection before delivery.
pub fn check_required_fields<'a>(
    metas: impl IntoIterator<Item = &'a PhotoMetadata>,
) -> RequiredFieldsReport {
    let mut report = RequiredFieldsReport::default();
    for m in metas {
        report.checked_count += 1;
        if m.headline.trim().is_empty() {
            report.missing_headline += 1;
        }
        if m.description.trim().is_empty() {
            report.missing_description += 1;
        }
        if m.creators.iter().all(|c| c.trim().is_empty()) {
            report.missing_creator += 1;
        }
        if m.copyright.trim().is_empty() {
            report.missing_copyright += 1;
        }
    }
    report
}

/// Resolve the output filename for an exported photo using the preset's pattern.
pub fn resolve_export_filename(
    preset: &ExportPreset,
    src_path: &Path,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
    sequence_index: usize,
) -> String {
    let ctx = VariableContext {
        photo_path: src_path,
        metadata: meta,
        technical: tech,
        custom_vars,
        sequence_index,
    };
    let raw_stem = if preset.filename_pattern.trim().is_empty() {
        src_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("photo")
            .to_string()
    } else {
        resolve_variables(&preset.filename_pattern, &ctx)
    };
    let stem = sanitize_filename_stem(&raw_stem);
    format!("{stem}.{}", preset.format.extension())
}

/// Render, resize, watermark, encode, and embed IPTC/XMP metadata for a single photo export job.
pub fn export_single_photo(
    decoder: &dyn PhotoDecoder,
    src_path: &Path,
    out_path: &Path,
    settings: &EditSettings,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
    sequence_index: usize,
    preset: &ExportPreset,
) -> Result<(u32, u32)> {
    let mut resolved_meta = meta.clone();
    resolve_metadata_in_place(&mut resolved_meta, src_path, tech, custom_vars, sequence_index);

    let full = decoder.load_linear_full(src_path)?;
    let (w, h, rgb8) = full.render_rgb8_rotated(settings);
    let mut img = RgbImage::from_raw(w, h, rgb8)
        .ok_or_else(|| anyhow!("construct export RGB buffer"))?;

    // Optional long-edge downscale
    if let Some(max_edge) = preset.max_long_edge
        && max_edge >= 64
        && (img.width() > max_edge || img.height() > max_edge)
    {
        let dyn_img = DynamicImage::ImageRgb8(img);
        img = dyn_img
            .resize(max_edge, max_edge, image::imageops::FilterType::Lanczos3)
            .to_rgb8();
    }

    // Optional text watermark
    if preset.watermark_enabled && !preset.watermark_text.trim().is_empty() {
        let ctx = VariableContext {
            photo_path: src_path,
            metadata: &resolved_meta,
            technical: tech,
            custom_vars,
            sequence_index,
        };
        let wm_text = resolve_variables(&preset.watermark_text, &ctx);
        if !wm_text.trim().is_empty() {
            apply_text_watermark(
                &mut img,
                wm_text.trim(),
                preset.watermark_position,
                preset.watermark_opacity,
            );
        }
    }

    let final_w = img.width();
    let final_h = img.height();

    // Encode with explicit format & JPEG quality
    let ext_override = out_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let effective_fmt = match ext_override.as_deref() {
        Some("png") => ExportFormat::Png,
        Some("tif") | Some("tiff") => ExportFormat::Tiff,
        Some("jpg") | Some("jpeg") => ExportFormat::Jpeg,
        _ => preset.format,
    };

    let has_redactions = !settings.redactions.is_empty()
        || settings
            .layers
            .iter()
            .any(|l| l.enabled && l.anonymizer_enabled);
    let baked_opt = (!settings.is_identity()).then_some(settings);
    let export_opts = crate::metadata::xmp::XmpExportOptions {
        creator_tool: Some("Aagedal Photo Agent Rust"),
        baked_edits: baked_opt,
        strip_redaction_regions: has_redactions,
        normalize_orientation: true,
    };

    let minimal_meta = || PhotoMetadata {
        creators: resolved_meta.creators.clone(),
        copyright: resolved_meta.copyright.clone(),
        rights_usage_terms: resolved_meta.rights_usage_terms.clone(),
        credit: resolved_meta.credit.clone(),
        source: resolved_meta.source.clone(),
        digital_source_type: resolved_meta.digital_source_type,
        has_saved_metadata: true,
        ..Default::default()
    };

    match effective_fmt {
        ExportFormat::Jpeg => {
            let mut jpeg_buf = Vec::new();
            {
                let quality = preset.jpeg_quality.clamp(50, 100);
                let mut encoder = JpegEncoder::new_with_quality(&mut jpeg_buf, quality);
                encoder
                    .encode(
                        img.as_raw(),
                        final_w,
                        final_h,
                        image::ExtendedColorType::Rgb8,
                    )
                    .with_context(|| format!("encode JPEG {}", out_path.display()))?;
            }
            match preset.metadata_policy {
                ExportMetadataPolicy::FullIptcXmp => {
                    // Build clean normalized EXIF APP1 (Orientation=1, no stale dimensions/thumbnails/MakerNotes)
                    // so RAW/CR3/JXL/HEIC/PNG/TIFF/JPEG camera EXIF & GPS all survive intact.
                    let exif_app1 =
                        crate::metadata::exif::build_exif_app1(tech, Some(&resolved_meta), 1);
                    jpeg_buf = crate::metadata::jpeg::inject_jpeg_exif_app1(&jpeg_buf, &exif_app1);
                    jpeg_buf = crate::metadata::jpeg::rewrite_export_jpeg_bytes(
                        &jpeg_buf,
                        &resolved_meta,
                        &export_opts,
                    )
                    .with_context(|| format!("embed export IPTC+XMP in {}", out_path.display()))?;
                    let verified = crate::metadata::jpeg::parse_jpeg_bytes(&jpeg_buf)
                        .with_context(|| format!("verify export JPEG {}", out_path.display()))?;
                    crate::metadata::verify_written_metadata(&resolved_meta, &verified.metadata)
                        .with_context(|| {
                            format!("verify export JPEG metadata {}", out_path.display())
                        })?;
                }
                ExportMetadataPolicy::CopyrightOnly => {
                    let min_m = minimal_meta();
                    let min_opts = crate::metadata::xmp::XmpExportOptions {
                        creator_tool: Some("Aagedal Photo Agent Rust"),
                        baked_edits: None,
                        strip_redaction_regions: true,
                        normalize_orientation: true,
                    };
                    jpeg_buf = crate::metadata::jpeg::rewrite_export_jpeg_bytes(
                        &jpeg_buf, &min_m, &min_opts,
                    )
                    .with_context(|| format!("embed copyright in {}", out_path.display()))?;
                }
                ExportMetadataPolicy::StripAll => {}
            }
            crate::metadata::jpeg::atomic_write(out_path, &jpeg_buf)
                .with_context(|| format!("write export JPEG {}", out_path.display()))?;
        }
        ExportFormat::Png => {
            let mut png_cursor = std::io::Cursor::new(Vec::new());
            img.write_to(&mut png_cursor, image::ImageFormat::Png)
                .with_context(|| format!("encode PNG {}", out_path.display()))?;
            let mut png_buf = png_cursor.into_inner();
            match preset.metadata_policy {
                ExportMetadataPolicy::FullIptcXmp => {
                    let exif_tiff =
                        crate::metadata::exif::build_exif_tiff(tech, Some(&resolved_meta), 1);
                    png_buf = crate::metadata::png::rewrite_export_png_bytes(
                        &png_buf,
                        &resolved_meta,
                        Some(&exif_tiff),
                        &export_opts,
                    )
                    .with_context(|| format!("embed export EXIF+XMP in {}", out_path.display()))?;
                    let verified = crate::metadata::png::parse_png_bytes(&png_buf)
                        .with_context(|| format!("verify export PNG {}", out_path.display()))?;
                    crate::metadata::verify_written_metadata(&resolved_meta, &verified.metadata)
                        .with_context(|| {
                            format!("verify export PNG metadata {}", out_path.display())
                        })?;
                }
                ExportMetadataPolicy::CopyrightOnly => {
                    let min_m = minimal_meta();
                    let min_opts = crate::metadata::xmp::XmpExportOptions {
                        creator_tool: Some("Aagedal Photo Agent Rust"),
                        baked_edits: None,
                        strip_redaction_regions: true,
                        normalize_orientation: true,
                    };
                    png_buf = crate::metadata::png::rewrite_export_png_bytes(
                        &png_buf, &min_m, None, &min_opts,
                    )
                    .with_context(|| format!("embed copyright in {}", out_path.display()))?;
                }
                ExportMetadataPolicy::StripAll => {}
            }
            crate::metadata::jpeg::atomic_write(out_path, &png_buf)
                .with_context(|| format!("write export PNG {}", out_path.display()))?;
        }
        ExportFormat::Tiff => {
            let mut tiff_cursor = std::io::Cursor::new(Vec::new());
            img.write_to(&mut tiff_cursor, image::ImageFormat::Tiff)
                .with_context(|| format!("encode TIFF {}", out_path.display()))?;
            let mut tiff_buf = tiff_cursor.into_inner();
            match preset.metadata_policy {
                ExportMetadataPolicy::FullIptcXmp => {
                    tiff_buf = crate::metadata::tiff::rewrite_export_tiff_bytes(
                        &tiff_buf,
                        &resolved_meta,
                        tech,
                        &export_opts,
                    )
                    .with_context(|| format!("embed export EXIF+IPTC+XMP in {}", out_path.display()))?;
                    let verified = crate::metadata::tiff::parse_tiff_bytes(&tiff_buf)
                        .with_context(|| format!("verify export TIFF {}", out_path.display()))?;
                    crate::metadata::verify_written_metadata(&resolved_meta, &verified.metadata)
                        .with_context(|| {
                            format!("verify export TIFF metadata {}", out_path.display())
                        })?;
                }
                ExportMetadataPolicy::CopyrightOnly => {
                    let min_m = minimal_meta();
                    let min_opts = crate::metadata::xmp::XmpExportOptions {
                        creator_tool: Some("Aagedal Photo Agent Rust"),
                        baked_edits: None,
                        strip_redaction_regions: true,
                        normalize_orientation: true,
                    };
                    tiff_buf = crate::metadata::tiff::rewrite_tiff_bytes(
                        &tiff_buf,
                        &min_m,
                        None,
                        None,
                        Some(&min_opts),
                    )
                    .with_context(|| format!("embed copyright in {}", out_path.display()))?;
                }
                ExportMetadataPolicy::StripAll => {}
            }
            crate::metadata::jpeg::atomic_write(out_path, &tiff_buf)
                .with_context(|| format!("write export TIFF {}", out_path.display()))?;
        }
    }

    Ok((final_w, final_h))
}

/// Apply a crisp pure-Rust bitmap text watermark with subtle drop shadow.
pub fn apply_text_watermark(
    img: &mut RgbImage,
    text: &str,
    position: WatermarkPosition,
    opacity: f32,
) {
    let (iw, ih) = img.dimensions();
    if iw < 64 || ih < 64 || text.is_empty() {
        return;
    }

    let chars: Vec<char> = text.chars().collect();
    let max_dim = iw.max(ih) as f32;
    let scale = ((max_dim / 520.0).round() as i32).clamp(2, 14);
    let glyph_w = 5 * scale;
    let glyph_h = 7 * scale;
    let advance = 6 * scale;
    let total_w = (chars.len() as i32) * advance - scale;
    let margin = (max_dim * 0.025).round() as i32;

    let (origin_x, origin_y) = match position {
        WatermarkPosition::BottomRight => (
            (iw as i32 - total_w - margin).max(4),
            (ih as i32 - glyph_h - margin).max(4),
        ),
        WatermarkPosition::BottomLeft => (margin, (ih as i32 - glyph_h - margin).max(4)),
        WatermarkPosition::Center => (
            ((iw as i32 - total_w) / 2).max(4),
            ((ih as i32 - glyph_h) / 2).max(4),
        ),
    };

    let alpha = opacity.clamp(0.1, 1.0);
    let shadow_alpha = (alpha * 0.65).clamp(0.05, 0.8);
    let shadow_off = (scale / 2).max(1);

    let blend_pixel = |img: &mut RgbImage, x: i32, y: i32, fg: [u8; 3], a: f32| {
        if x < 0 || y < 0 || x >= iw as i32 || y >= ih as i32 {
            return;
        }
        let px = img.get_pixel_mut(x as u32, y as u32);
        let inv = 1.0 - a;
        px.0[0] = (px.0[0] as f32 * inv + fg[0] as f32 * a).round() as u8;
        px.0[1] = (px.0[1] as f32 * inv + fg[1] as f32 * a).round() as u8;
        px.0[2] = (px.0[2] as f32 * inv + fg[2] as f32 * a).round() as u8;
    };

    // Draw subtle shadow first, then crisp white glyphs
    for (ci, &ch) in chars.iter().enumerate() {
        let bitmap = glyph_5x7(ch);
        let gx = origin_x + (ci as i32) * advance;
        for (row_idx, &row_bits) in bitmap.iter().enumerate() {
            for col_idx in 0..5 {
                if (row_bits >> (4 - col_idx)) & 1 != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px_x = gx + col_idx * scale + sx;
                            let px_y = origin_y + (row_idx as i32) * scale + sy;
                            blend_pixel(
                                img,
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
        let bitmap = glyph_5x7(ch);
        let gx = origin_x + (ci as i32) * advance;
        for (row_idx, &row_bits) in bitmap.iter().enumerate() {
            for col_idx in 0..5 {
                if (row_bits >> (4 - col_idx)) & 1 != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px_x = gx + col_idx * scale + sx;
                            let px_y = origin_y + (row_idx as i32) * scale + sy;
                            blend_pixel(img, px_x, px_y, [255, 255, 255], alpha);
                        }
                    }
                }
            }
        }
    }
    let _ = glyph_w;
}

/// Compact 5×7 pixel font covering uppercase/lowercase ASCII, digits, punctuation, `©`, and Nordic letters.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '©' => [0x0E, 0x11, 0x16, 0x14, 0x16, 0x11, 0x0E],
        'Ø' | 'ø' => [0x0F, 0x13, 0x15, 0x15, 0x15, 0x19, 0x1E],
        'Å' | 'å' => [0x04, 0x00, 0x0E, 0x11, 0x1F, 0x11, 0x11],
        'Æ' | 'æ' => [0x0F, 0x14, 0x14, 0x1F, 0x14, 0x14, 0x17],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '@' => [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        _ => [0x00, 0x0E, 0x0A, 0x0A, 0x0A, 0x0E, 0x00],
    }
}

pub fn default_export_presets() -> Vec<ExportPreset> {
    vec![
        ExportPreset {
            name: "Wire Agency JPEG".to_string(),
            format: ExportFormat::Jpeg,
            jpeg_quality: 90,
            max_long_edge: Some(3000),
            filename_pattern: "{dateCaptured:YYYYMMDD}_{filenameNoExt}".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            watermark_enabled: false,
            watermark_text: "© {year} {creator}".to_string(),
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.65,
            check_required_fields: true,
        },
        ExportPreset {
            name: "Web / Social".to_string(),
            format: ExportFormat::Jpeg,
            jpeg_quality: 82,
            max_long_edge: Some(2048),
            filename_pattern: "{filenameNoExt}_web".to_string(),
            metadata_policy: ExportMetadataPolicy::CopyrightOnly,
            watermark_enabled: false,
            watermark_text: "© {year} {creator}".to_string(),
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.60,
            check_required_fields: false,
        },
        ExportPreset {
            name: "Client Proof (Watermark)".to_string(),
            format: ExportFormat::Jpeg,
            jpeg_quality: 80,
            max_long_edge: Some(1600),
            filename_pattern: "{filenameNoExt}_proof".to_string(),
            metadata_policy: ExportMetadataPolicy::CopyrightOnly,
            watermark_enabled: true,
            watermark_text: "© {year} {creator}".to_string(),
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.72,
            check_required_fields: false,
        },
        ExportPreset {
            name: "Full-Res Archive (PNG)".to_string(),
            format: ExportFormat::Png,
            jpeg_quality: 100,
            max_long_edge: None,
            filename_pattern: "{filenameNoExt}".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            watermark_enabled: false,
            watermark_text: String::new(),
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.65,
            check_required_fields: true,
        },
    ]
}

pub fn load_export_presets() -> Vec<ExportPreset> {
    let path = app_config_dir().join("export_presets.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<ExportPreset>>(&text)
        && !list.is_empty()
    {
        return list;
    }
    default_export_presets()
}

pub fn save_export_presets(presets: &[ExportPreset]) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(presets) {
        let _ = std::fs::write(dir.join("export_presets.json"), json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::RawlerDecoder;
    use crate::metadata::read_metadata;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn required_fields_report_catches_missing_editorial_fields() {
        let full = PhotoMetadata {
            headline: "Press Briefing".to_string(),
            description: "Oslo conference.".to_string(),
            creators: vec!["Truls Aagedal".to_string()],
            copyright: "© 2026 Truls Aagedal".to_string(),
            ..Default::default()
        };
        let empty = PhotoMetadata::default();

        let report = check_required_fields([&full, &empty]);
        assert_eq!(report.checked_count, 2);
        assert!(report.has_warnings());
        assert_eq!(report.missing_headline, 1);
        assert_eq!(report.missing_description, 1);
        assert_eq!(report.missing_creator, 1);
        assert_eq!(report.missing_copyright, 1);
    }

    #[test]
    fn export_single_photo_resizes_watermarks_and_embeds_iptc() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_export_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let src = tmp.join("source.png");
        let img = RgbImage::from_pixel(400, 200, image::Rgb([30, 50, 80]));
        img.save(&src).unwrap();

        let meta = PhotoMetadata {
            headline: "Test Headline".to_string(),
            description: "Test Caption {city}".to_string(),
            creators: vec!["Truls Aagedal".to_string()],
            copyright: "© 2026 Truls Aagedal".to_string(),
            location_created: crate::metadata::LocationInfo {
                city: "Oslo".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };

        let preset = ExportPreset {
            name: "Unit".to_string(),
            format: ExportFormat::Jpeg,
            jpeg_quality: 88,
            max_long_edge: Some(200),
            filename_pattern: "{filenameNoExt}_out".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            watermark_enabled: true,
            watermark_text: "© {creator}".to_string(),
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.8,
            check_required_fields: true,
        };

        let out = tmp.join("source_out.jpg");
        let decoder = RawlerDecoder::new();
        let (w, h) = export_single_photo(
            &decoder,
            &src,
            &out,
            &EditSettings::default(),
            &meta,
            &TechnicalMeta::default(),
            &BTreeMap::new(),
            1,
            &preset,
        )
        .unwrap();

        assert_eq!((w, h), (200, 100));
        let exported_img = image::open(&out).unwrap().to_rgb8();
        assert_eq!(exported_img.dimensions(), (200, 100));
        // Watermark should brighten pixels near bottom-right relative to base [30, 50, 80]
        let max_luma_br = (100..200)
            .flat_map(|x| (60..100).map(move |y| (x, y)))
            .map(|(x, y)| exported_img.get_pixel(x, y).0[0])
            .max()
            .unwrap_or(0);
        assert!(max_luma_br > 120, "expected visible watermark pixels");

        let read_back = read_metadata(&out);
        assert_eq!(read_back.metadata.headline, "Test Headline");
        assert_eq!(read_back.metadata.description, "Test Caption Oslo");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn export_preserves_exif_normalizes_orientation_and_embeds_in_tiff_and_png() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_export_exif_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let src = tmp.join("source.png");
        let img = RgbImage::from_pixel(64, 48, image::Rgb([80, 90, 100]));
        img.save(&src).unwrap();

        let meta = PhotoMetadata {
            headline: "Wire Dispatch".to_string(),
            description: "Embargoed event".to_string(),
            creators: vec!["Ada Lovelace".to_string()],
            copyright: "© 2026 Agency".to_string(),
            ..Default::default()
        };
        let tech = TechnicalMeta {
            make: Some("Canon".to_string()),
            model: Some("Canon EOS R5 Mark II".to_string()),
            lens: Some("RF50mm F1.2 L USM".to_string()),
            captured: Some("2026-07-01 10:15:00".to_string()),
            iso: Some(1600),
            fnumber: Some(2.0),
            exposure_time_secs: Some(1.0 / 500.0),
            focal_length_mm: Some(50.0),
            orientation: 6, // Rotated portrait in source; must normalize to 1 in exported pixels!
            gps_latitude: Some(59.9139),
            gps_longitude: Some(10.7522),
            ..Default::default()
        };

        let decoder = RawlerDecoder::new();
        for (fmt, ext) in [
            (ExportFormat::Jpeg, "jpg"),
            (ExportFormat::Png, "png"),
            (ExportFormat::Tiff, "tif"),
        ] {
            let preset = ExportPreset {
                name: "Test".to_string(),
                format: fmt,
                jpeg_quality: 90,
                max_long_edge: None,
                filename_pattern: "{filenameNoExt}".to_string(),
                metadata_policy: ExportMetadataPolicy::FullIptcXmp,
                watermark_enabled: false,
                watermark_text: String::new(),
                watermark_position: WatermarkPosition::BottomRight,
                watermark_opacity: 0.7,
                check_required_fields: false,
            };
            let out = tmp.join(format!("out.{ext}"));
            export_single_photo(
                &decoder,
                &src,
                &out,
                &EditSettings::default(),
                &meta,
                &tech,
                &BTreeMap::new(),
                1,
                &preset,
            )
            .expect("export should succeed");

            // Must embed directly inside the exported file (no stray .xmp sidecar)
            assert!(
                !out.with_extension("xmp").exists(),
                "Exported {ext} should embed metadata internally, not write sidecar"
            );
            let rb = read_metadata(&out);
            assert_eq!(rb.metadata.headline, "Wire Dispatch");
            assert_eq!(rb.metadata.creators, vec!["Ada Lovelace".to_string()]);
            assert_eq!(rb.technical.camera.as_deref(), Some("Canon EOS R5 Mark II"));
            assert_eq!(rb.technical.iso, Some(1600));
            assert_eq!(rb.technical.orientation, 1);
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
