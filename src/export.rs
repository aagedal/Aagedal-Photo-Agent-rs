use crate::decoder::PhotoDecoder;
use crate::edits::{EditSettings, LinearImage, ToneMappingMode, agx_tonemap_linear};
pub use crate::metadata::icc::ExportColorSpace;
use crate::metadata::{PhotoMetadata, TechnicalMeta};
use crate::rename::sanitize_filename_stem;
use crate::templates::{
    VariableContext, app_config_dir, resolve_metadata_in_place, resolve_variables,
};
use anyhow::{Context, Result, anyhow};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageBuffer, Rgb, RgbImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportBitDepth {
    #[default]
    Bit8,
    Bit16,
}

impl ExportBitDepth {
    pub const ALL: [ExportBitDepth; 2] = [Self::Bit8, Self::Bit16];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bit8 => "8-bit Standard",
            Self::Bit16 => "16-bit Archival",
        }
    }
}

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
    TopLeft,
    TopRight,
    #[default]
    BottomRight,
    BottomLeft,
    Center,
    Tiled,
}

impl WatermarkPosition {
    pub const ALL: [WatermarkPosition; 6] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
        Self::Center,
        Self::Tiled,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top-L",
            Self::TopRight => "Top-R",
            Self::BottomRight => "Bot-R",
            Self::BottomLeft => "Bot-L",
            Self::Center => "Center",
            Self::Tiled => "Tiled",
        }
    }
}

/// Which Develop edit versions to write when exporting a photo that has named versions (PR #156).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportEditVersionsMode {
    /// Export Main Edit (or Default version) plus every named version suffixed by version name.
    #[default]
    AllVersions,
    /// Export only the photo's Main Edit (honoring any version marked "Set as Default").
    MainOnly,
}

impl ExportEditVersionsMode {
    pub const ALL: [Self; 2] = [Self::AllVersions, Self::MainOnly];

    pub fn label(self) -> &'static str {
        match self {
            Self::AllVersions => "All Edit Versions",
            Self::MainOnly => "Main Version Only",
        }
    }
}

/// Export configuration preset saved in `export_presets.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportPreset {
    pub name: String,
    pub format: ExportFormat,
    /// Output bit depth for PNG and TIFF (`Bit8` or `Bit16` archival). Ignored for JPEG.
    pub bit_depth: ExportBitDepth,
    pub jpeg_quality: u8, // 60..=100
    /// Optional maximum long-edge pixel dimension (`None` = Original resolution).
    pub max_long_edge: Option<u32>,
    /// Target output RGB color space (`sRGB`, `Display P3`, `Adobe RGB`, `Rec. 2020`).
    pub color_space: ExportColorSpace,
    /// Embed the matching ICC v2 profile in exported JPEG/PNG/TIFF files.
    pub embed_icc_profile: bool,
    pub filename_pattern: String,
    pub metadata_policy: ExportMetadataPolicy,
    pub edit_versions_mode: ExportEditVersionsMode,
    pub watermark_enabled: bool,
    pub watermark_text: String,
    /// Optional PNG/RGBA logo file path overlaid instead of (or in addition to) text watermark.
    pub watermark_image_path: Option<PathBuf>,
    /// Logo width relative to image shorter dimension (`0.05..=0.50`, default `0.18`).
    pub watermark_scale: f32,
    pub watermark_position: WatermarkPosition,
    pub watermark_opacity: f32, // 0.15..=1.0
    pub check_required_fields: bool,
}

impl Default for ExportPreset {
    fn default() -> Self {
        Self {
            name: "Wire Agency JPEG".to_string(),
            format: ExportFormat::Jpeg,
            bit_depth: ExportBitDepth::Bit8,
            jpeg_quality: 90,
            max_long_edge: Some(3000),
            color_space: ExportColorSpace::Srgb,
            embed_icc_profile: true,
            filename_pattern: "{dateCaptured:YYYYMMDD}_{filenameNoExt}".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            edit_versions_mode: ExportEditVersionsMode::AllVersions,
            watermark_enabled: false,
            watermark_text: "© {year} {creator}".to_string(),
            watermark_image_path: None,
            watermark_scale: 0.18,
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

/// Export every named `EditVersion` snapshot on `settings` (or the current state if `versions` is
/// empty) into `out_dir`, naming each file `{base_stem}_{version_slug}.{ext}`.
pub fn export_all_named_versions(
    decoder: &dyn PhotoDecoder,
    src_path: &Path,
    out_dir: &Path,
    settings: &EditSettings,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
    sequence_index: usize,
    preset: &ExportPreset,
) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out_dir)?;
    let base_name = resolve_export_filename(preset, src_path, meta, tech, custom_vars, sequence_index);
    let base_stem = Path::new(&base_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("photo");
    let ext = preset.format.extension();

    if settings.versions.is_empty() {
        let out_path = out_dir.join(&base_name);
        export_single_photo(
            decoder,
            src_path,
            &out_path,
            settings,
            meta,
            tech,
            custom_vars,
            sequence_index,
            preset,
        )?;
        return Ok(vec![out_path]);
    }

    // Decode the full-res linear source ONCE and reuse across all named versions
    let effective_profile = settings.raw_decode_profile.unwrap_or_default();
    let full = decoder.load_linear_full_with_profile(src_path, effective_profile)?;
    let mut exported = Vec::with_capacity(settings.versions.len());
    for (idx, ver) in settings.versions.iter().enumerate() {
        let mut ver_settings: EditSettings = serde_json::from_str(&ver.settings_json)
            .unwrap_or_else(|_| settings.clone());
        // Preserve active redactions from Main across version exports (PR #156)
        for r in &settings.redactions {
            if !ver_settings.redactions.contains(r) {
                ver_settings.redactions.push(*r);
            }
        }
        let slug = sanitize_filename_stem(ver.name.trim());
        let suffix = if slug.is_empty() {
            format!("v{}", idx + 1)
        } else {
            slug
        };
        let out_path = out_dir.join(format!("{base_stem}_{suffix}.{ext}"));
        export_single_photo_from_linear(
            &full,
            src_path,
            &out_path,
            &ver_settings,
            meta,
            tech,
            custom_vars,
            sequence_index,
            preset,
        )?;
        exported.push(out_path);
    }
    Ok(exported)
}

/// Export a photo respecting `preset.edit_versions_mode` and `settings.default_version_id` (PR #156):
/// - `MainOnly`: exports the default version (or Main Edit) to `{base_stem}.{ext}`.
/// - `AllVersions`: exports Main Edit to `{base_stem}.{ext}` plus each named version to
///   `{base_stem}_{sanitized_version_name}.{ext}` (decoding full-res RAW only once).
#[allow(clippy::too_many_arguments)]
pub fn export_photo_with_versions_mode(
    decoder: &dyn PhotoDecoder,
    src_path: &Path,
    out_dir: &Path,
    settings: &EditSettings,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
    sequence_index: usize,
    preset: &ExportPreset,
) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out_dir)?;
    let base_name =
        resolve_export_filename(preset, src_path, meta, tech, custom_vars, sequence_index);
    let base_stem = Path::new(&base_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("photo");
    let ext = preset.format.extension();

    if preset.edit_versions_mode == ExportEditVersionsMode::MainOnly || settings.versions.is_empty()
    {
        let resolved = settings.resolve_export_settings();
        let out_path = out_dir.join(&base_name);
        export_single_photo(
            decoder,
            src_path,
            &out_path,
            &resolved,
            meta,
            tech,
            custom_vars,
            sequence_index,
            preset,
        )?;
        return Ok(vec![out_path]);
    }

    let effective_profile = settings.raw_decode_profile.unwrap_or_default();
    let full = decoder.load_linear_full_with_profile(src_path, effective_profile)?;
    let mut exported = Vec::with_capacity(settings.versions.len() + 1);

    // 1. Export Main Edit
    let main_out = out_dir.join(&base_name);
    export_single_photo_from_linear(
        &full,
        src_path,
        &main_out,
        settings,
        meta,
        tech,
        custom_vars,
        sequence_index,
        preset,
    )?;
    exported.push(main_out);

    // 2. Export every named version with sanitized suffix
    let mut used_suffixes = std::collections::HashSet::new();
    for (idx, ver) in settings.versions.iter().enumerate() {
        let mut ver_settings: EditSettings =
            serde_json::from_str(&ver.settings_json).unwrap_or_else(|_| settings.clone());
        for r in &settings.redactions {
            if !ver_settings.redactions.contains(r) {
                ver_settings.redactions.push(*r);
            }
        }
        let slug = sanitize_filename_stem(ver.name.trim());
        let mut suffix = if slug.is_empty() {
            format!("v{}", idx + 1)
        } else {
            slug
        };
        if !used_suffixes.insert(suffix.to_ascii_lowercase()) {
            suffix = format!("{suffix}_{}", idx + 1);
            used_suffixes.insert(suffix.to_ascii_lowercase());
        }
        let out_path = out_dir.join(format!("{base_stem}_{suffix}.{ext}"));
        export_single_photo_from_linear(
            &full,
            src_path,
            &out_path,
            &ver_settings,
            meta,
            tech,
            custom_vars,
            sequence_index,
            preset,
        )?;
        exported.push(out_path);
    }
    Ok(exported)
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
    let effective_profile = settings.raw_decode_profile.unwrap_or_default();
    let full = decoder.load_linear_full_with_profile(src_path, effective_profile)?;
    export_single_photo_from_linear(
        &full,
        src_path,
        out_path,
        settings,
        meta,
        tech,
        custom_vars,
        sequence_index,
        preset,
    )
}

#[allow(clippy::too_many_arguments)]
fn export_single_photo_from_linear(
    full: &LinearImage,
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

    // Determine effective output format & whether true 16-bit archival encoding is active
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
    let use_16bit = preset.bit_depth == ExportBitDepth::Bit16
        && matches!(effective_fmt, ExportFormat::Png | ExportFormat::Tiff);

    let has_redactions = !settings.redactions.is_empty()
        || settings
            .layers
            .iter()
            .any(|l| l.enabled && l.anonymizer_enabled);
    let has_post_srgb_effects = settings.clarity.abs() > 0.25
        || settings.sharpness.abs() > 0.25
        || settings.luma_noise_reduction > 0.25
        || settings.chroma_noise_reduction > 0.25
        || settings.grain_amount > 0.25
        || settings.halation > 0.25
        || settings.bloom > 0.25
        || settings.edge_blur > 0.25
        || settings
            .layers
            .iter()
            .any(|l| l.enabled && l.kind == crate::edits::MaskKind::Lut && l.lut_path.is_some())
        || settings.watermarks.iter().any(|w| w.enabled);

    let resolved_wm_text: Option<String> =
        if preset.watermark_enabled && !preset.watermark_text.trim().is_empty() {
            let ctx = VariableContext {
                photo_path: src_path,
                metadata: &resolved_meta,
                technical: tech,
                custom_vars,
                sequence_index,
            };
            let t = resolve_variables(&preset.watermark_text, &ctx);
            let trimmed = t.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        } else {
            None
        };
    let wm_img_path = preset
        .watermark_enabled
        .then(|| preset.watermark_image_path.as_deref())
        .flatten()
        .filter(|p| p.is_file());

    let icc_profile_bytes = preset
        .embed_icc_profile
        .then(|| crate::metadata::icc::build_icc_profile(preset.color_space));

    let (final_w, final_h, encoded_img_8, encoded_img_16) = if use_16bit {
        let mut img16: ImageBuffer<Rgb<u16>, Vec<u16>> = if !has_redactions && !has_post_srgb_effects
        {
            // True end-to-end float32 linear -> target gamut 16-bit encoding (zero 8-bit banding,
            // zero wasted BGRA display buffer!)
            let mut lin = full.render_linear_only(settings, true);
            let (w, h) = (lin.width, lin.height);
            // Apply SDR tone-mapping operator (AgX or soft-clip) in float32 linear space in parallel
            let apply_agx = settings.tone_mapping == ToneMappingMode::AgX;
            let apply_soft = settings.has_tonal_or_color_edits();
            if apply_agx || apply_soft {
                lin.pixels.par_chunks_mut(4096 * 3).for_each(|chunk| {
                    for px in chunk.as_chunks_mut::<3>().0 {
                        let (mut r, mut g, mut b) = (px[0].max(0.0), px[1].max(0.0), px[2].max(0.0));
                        if apply_agx {
                            (r, g, b) = agx_tonemap_linear(r, g, b);
                        } else if r > 0.96 || g > 0.96 || b > 0.96 {
                            let sc = |x: f32| {
                                if x <= 0.96 {
                                    x
                                } else {
                                    let d = x - 0.96;
                                    0.96 + 0.04 * (d / (0.04 + d))
                                }
                            };
                            r = sc(r);
                            g = sc(g);
                            b = sc(b);
                        }
                        px[0] = r;
                        px[1] = g;
                        px[2] = b;
                    }
                });
            }
            let rgb16 = crate::metadata::icc::convert_linear_srgb_to_export_rgb16(
                &lin.pixels,
                preset.color_space,
            );
            ImageBuffer::from_raw(w, h, rgb16)
                .ok_or_else(|| anyhow!("construct 16-bit export RGB buffer"))?
        } else {
            // Preserve all post-sRGB detail/film/privacy redactions faithfully, then promote to 16-bit
            let (w, h, mut rgb8) = full.render_rgb8_rotated(settings);
            crate::metadata::icc::convert_srgb8_to_export_color_space(&mut rgb8, preset.color_space);
            let rgb16: Vec<u16> = rgb8.par_iter().map(|&v| (v as u16) * 257).collect();
            ImageBuffer::from_raw(w, h, rgb16)
                .ok_or_else(|| anyhow!("construct 16-bit export RGB buffer"))?
        };

        if let Some(max_edge) = preset.max_long_edge
            && max_edge >= 64
            && (img16.width() > max_edge || img16.height() > max_edge)
        {
            let dyn_img = DynamicImage::ImageRgb16(img16);
            img16 = dyn_img
                .resize(max_edge, max_edge, image::imageops::FilterType::Lanczos3)
                .to_rgb16();
        }
        if let Some(wm_path) = wm_img_path {
            apply_image_watermark_u16(
                &mut img16,
                wm_path,
                preset.watermark_position,
                preset.watermark_opacity,
                preset.watermark_scale,
            );
        } else if let Some(ref wm_text) = resolved_wm_text {
            apply_text_watermark_u16(
                &mut img16,
                wm_text,
                preset.watermark_position,
                preset.watermark_opacity,
            );
        }
        (img16.width(), img16.height(), None, Some(img16))
    } else {
        let (w, h, rgb8) = full.render_rgb8_rotated(settings);
        let mut img = RgbImage::from_raw(w, h, rgb8)
            .ok_or_else(|| anyhow!("construct export RGB buffer"))?;

        if let Some(max_edge) = preset.max_long_edge
            && max_edge >= 64
            && (img.width() > max_edge || img.height() > max_edge)
        {
            let dyn_img = DynamicImage::ImageRgb8(img);
            img = dyn_img
                .resize(max_edge, max_edge, image::imageops::FilterType::Lanczos3)
                .to_rgb8();
        }
        if let Some(wm_path) = wm_img_path {
            apply_image_watermark(
                &mut img,
                wm_path,
                preset.watermark_position,
                preset.watermark_opacity,
                preset.watermark_scale,
            );
        } else if let Some(ref wm_text) = resolved_wm_text {
            apply_text_watermark(
                &mut img,
                wm_text,
                preset.watermark_position,
                preset.watermark_opacity,
            );
        }
        crate::metadata::icc::convert_srgb8_to_export_color_space(img.as_mut(), preset.color_space);
        (img.width(), img.height(), Some(img), None)
    };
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
            let img = encoded_img_8.as_ref().ok_or_else(|| anyhow!("missing 8-bit JPEG buffer"))?;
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
            if let Some(ref icc) = icc_profile_bytes {
                jpeg_buf = crate::metadata::jpeg::inject_jpeg_icc_profile(&jpeg_buf, icc);
            }
            crate::metadata::jpeg::atomic_write(out_path, &jpeg_buf)
                .with_context(|| format!("write export JPEG {}", out_path.display()))?;
        }
        ExportFormat::Png => {
            let mut png_cursor = std::io::Cursor::new(Vec::new());
            if let Some(ref img16) = encoded_img_16 {
                img16
                    .write_to(&mut png_cursor, image::ImageFormat::Png)
                    .with_context(|| format!("encode 16-bit PNG {}", out_path.display()))?;
            } else if let Some(ref img) = encoded_img_8 {
                img.write_to(&mut png_cursor, image::ImageFormat::Png)
                    .with_context(|| format!("encode PNG {}", out_path.display()))?;
            }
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
            if let Some(ref icc) = icc_profile_bytes {
                png_buf = crate::metadata::png::inject_png_icc_profile(
                    &png_buf,
                    preset.color_space.png_profile_name(),
                    icc,
                )
                .with_context(|| format!("embed ICC profile in {}", out_path.display()))?;
            }
            crate::metadata::jpeg::atomic_write(out_path, &png_buf)
                .with_context(|| format!("write export PNG {}", out_path.display()))?;
        }
        ExportFormat::Tiff => {
            let mut tiff_cursor = std::io::Cursor::new(Vec::new());
            if let Some(ref img16) = encoded_img_16 {
                img16
                    .write_to(&mut tiff_cursor, image::ImageFormat::Tiff)
                    .with_context(|| format!("encode 16-bit TIFF {}", out_path.display()))?;
            } else if let Some(ref img) = encoded_img_8 {
                img.write_to(&mut tiff_cursor, image::ImageFormat::Tiff)
                    .with_context(|| format!("encode TIFF {}", out_path.display()))?;
            }
            let mut tiff_buf = tiff_cursor.into_inner();
            match preset.metadata_policy {
                ExportMetadataPolicy::FullIptcXmp => {
                    tiff_buf = crate::metadata::tiff::rewrite_export_tiff_bytes_with_icc(
                        &tiff_buf,
                        &resolved_meta,
                        tech,
                        &export_opts,
                        icc_profile_bytes.as_deref(),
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
                    tiff_buf = crate::metadata::tiff::rewrite_tiff_bytes_with_icc(
                        &tiff_buf,
                        &min_m,
                        None,
                        None,
                        Some(&min_opts),
                        icc_profile_bytes.as_deref(),
                    )
                    .with_context(|| format!("embed copyright in {}", out_path.display()))?;
                }
                ExportMetadataPolicy::StripAll => {
                    if let Some(ref icc) = icc_profile_bytes {
                        tiff_buf = crate::metadata::tiff::inject_tiff_icc_profile(&tiff_buf, icc)
                            .with_context(|| {
                                format!("embed ICC profile in {}", out_path.display())
                            })?;
                    }
                }
            }
            crate::metadata::jpeg::atomic_write(out_path, &tiff_buf)
                .with_context(|| format!("write export TIFF {}", out_path.display()))?;
        }
    }

    Ok((final_w, final_h))
}

fn watermark_origins(
    iw: i32,
    ih: i32,
    box_w: i32,
    box_h: i32,
    margin: i32,
    position: WatermarkPosition,
) -> Vec<(i32, i32)> {
    match position {
        WatermarkPosition::TopLeft => vec![(margin, margin)],
        WatermarkPosition::TopRight => vec![((iw - box_w - margin).max(4), margin)],
        WatermarkPosition::BottomRight => {
            vec![((iw - box_w - margin).max(4), (ih - box_h - margin).max(4))]
        }
        WatermarkPosition::BottomLeft => vec![(margin, (ih - box_h - margin).max(4))],
        WatermarkPosition::Center => vec![(((iw - box_w) / 2).max(4), ((ih - box_h) / 2).max(4))],
        WatermarkPosition::Tiled => {
            let mut pts = Vec::with_capacity(9);
            for gy in 0..3 {
                for gx in 0..3 {
                    let cx = ((iw * (gx * 2 + 1)) / 6) - box_w / 2;
                    let cy = ((ih * (gy * 2 + 1)) / 6) - box_h / 2;
                    pts.push((cx.clamp(4, (iw - box_w).max(4)), cy.clamp(4, (ih - box_h).max(4))));
                }
            }
            pts
        }
    }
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
    let glyph_h = 7 * scale;
    let advance = 6 * scale;
    let total_w = (chars.len() as i32) * advance - scale;
    let margin = (max_dim * 0.025).round() as i32;
    let origins = watermark_origins(iw as i32, ih as i32, total_w, glyph_h, margin, position);

    let alpha = if position == WatermarkPosition::Tiled {
        (opacity * 0.55).clamp(0.08, 0.7)
    } else {
        opacity.clamp(0.1, 1.0)
    };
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

    for (origin_x, origin_y) in origins {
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
    }
}

/// Apply crisp pure-Rust bitmap text watermark onto a 16-bit RGB export image.
pub fn apply_text_watermark_u16(
    img: &mut ImageBuffer<Rgb<u16>, Vec<u16>>,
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
    let glyph_h = 7 * scale;
    let advance = 6 * scale;
    let total_w = (chars.len() as i32) * advance - scale;
    let margin = (max_dim * 0.025).round() as i32;
    let origins = watermark_origins(iw as i32, ih as i32, total_w, glyph_h, margin, position);
    let alpha = if position == WatermarkPosition::Tiled {
        (opacity * 0.55).clamp(0.08, 0.7)
    } else {
        opacity.clamp(0.1, 1.0)
    };
    let shadow_alpha = (alpha * 0.65).clamp(0.05, 0.8);
    let shadow_off = (scale / 2).max(1);

    let blend = |img: &mut ImageBuffer<Rgb<u16>, Vec<u16>>, x: i32, y: i32, fg: f32, a: f32| {
        if x < 0 || y < 0 || x >= iw as i32 || y >= ih as i32 {
            return;
        }
        let px = img.get_pixel_mut(x as u32, y as u32);
        let inv = 1.0 - a;
        for ch in 0..3 {
            px.0[ch] = (px.0[ch] as f32 * inv + fg * a).round().clamp(0.0, 65535.0) as u16;
        }
    };

    for (origin_x, origin_y) in origins {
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
                                blend(img, px_x + shadow_off, px_y + shadow_off, 0.0, shadow_alpha);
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
                                blend(img, px_x, px_y, 65535.0, alpha);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn load_export_logo_cached(logo_path: &Path) -> Option<Arc<DynamicImage>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<DynamicImage>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(img) = guard.get(logo_path)
    {
        return Some(img.clone());
    }
    let loaded = Arc::new(image::open(logo_path).ok()?);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 16 {
            guard.clear();
        }
        guard.insert(logo_path.to_path_buf(), loaded.clone());
    }
    Some(loaded)
}

/// Composite an alpha-transparent PNG/RGBA logo watermark onto an 8-bit RGB image.
pub fn apply_image_watermark(
    img: &mut RgbImage,
    logo_path: &Path,
    position: WatermarkPosition,
    opacity: f32,
    scale_frac: f32,
) {
    let Some(logo_dyn) = load_export_logo_cached(logo_path) else {
        return;
    };
    let (iw, ih) = img.dimensions();
    if iw < 32 || ih < 32 {
        return;
    }
    let target_w = ((iw.min(ih) as f32) * scale_frac.clamp(0.05, 0.50)).round().max(16.0) as u32;
    let logo = logo_dyn
        .resize(target_w, target_w, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let (lw, lh) = logo.dimensions();
    let margin = ((iw.max(ih) as f32) * 0.025).round() as i32;
    let origins = watermark_origins(iw as i32, ih as i32, lw as i32, lh as i32, margin, position);
    let op = if position == WatermarkPosition::Tiled {
        (opacity * 0.55).clamp(0.08, 0.75)
    } else {
        opacity.clamp(0.05, 1.0)
    };

    for (ox, oy) in origins {
        for ly in 0..lh {
            let dy = oy + ly as i32;
            if dy < 0 || dy >= ih as i32 {
                continue;
            }
            for lx in 0..lw {
                let dx = ox + lx as i32;
                if dx < 0 || dx >= iw as i32 {
                    continue;
                }
                let src = logo.get_pixel(lx, ly).0;
                let a = (src[3] as f32 / 255.0) * op;
                if a <= 0.002 {
                    continue;
                }
                let inv = 1.0 - a;
                let dst = img.get_pixel_mut(dx as u32, dy as u32);
                dst.0[0] = (dst.0[0] as f32 * inv + src[0] as f32 * a).round() as u8;
                dst.0[1] = (dst.0[1] as f32 * inv + src[1] as f32 * a).round() as u8;
                dst.0[2] = (dst.0[2] as f32 * inv + src[2] as f32 * a).round() as u8;
            }
        }
    }
}

/// Composite an alpha-transparent PNG/RGBA logo watermark onto a 16-bit RGB image.
pub fn apply_image_watermark_u16(
    img: &mut ImageBuffer<Rgb<u16>, Vec<u16>>,
    logo_path: &Path,
    position: WatermarkPosition,
    opacity: f32,
    scale_frac: f32,
) {
    let Some(logo_dyn) = load_export_logo_cached(logo_path) else {
        return;
    };
    let (iw, ih) = img.dimensions();
    if iw < 32 || ih < 32 {
        return;
    }
    let target_w = ((iw.min(ih) as f32) * scale_frac.clamp(0.05, 0.50)).round().max(16.0) as u32;
    let logo = logo_dyn
        .resize(target_w, target_w, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let (lw, lh) = logo.dimensions();
    let margin = ((iw.max(ih) as f32) * 0.025).round() as i32;
    let origins = watermark_origins(iw as i32, ih as i32, lw as i32, lh as i32, margin, position);
    let op = if position == WatermarkPosition::Tiled {
        (opacity * 0.55).clamp(0.08, 0.75)
    } else {
        opacity.clamp(0.05, 1.0)
    };

    for (ox, oy) in origins {
        for ly in 0..lh {
            let dy = oy + ly as i32;
            if dy < 0 || dy >= ih as i32 {
                continue;
            }
            for lx in 0..lw {
                let dx = ox + lx as i32;
                if dx < 0 || dx >= iw as i32 {
                    continue;
                }
                let src = logo.get_pixel(lx, ly).0;
                let a = (src[3] as f32 / 255.0) * op;
                if a <= 0.002 {
                    continue;
                }
                let inv = 1.0 - a;
                let dst = img.get_pixel_mut(dx as u32, dy as u32);
                dst.0[0] = (dst.0[0] as f32 * inv + (src[0] as f32 * 257.0) * a).round() as u16;
                dst.0[1] = (dst.0[1] as f32 * inv + (src[1] as f32 * 257.0) * a).round() as u16;
                dst.0[2] = (dst.0[2] as f32 * inv + (src[2] as f32 * 257.0) * a).round() as u16;
            }
        }
    }
}

/// Compact 5×7 pixel font covering uppercase/lowercase ASCII, digits, punctuation, `©`, and Nordic letters.
pub(crate) fn glyph_5x7(ch: char) -> [u8; 7] {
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
            bit_depth: ExportBitDepth::Bit8,
            jpeg_quality: 90,
            max_long_edge: Some(3000),
            color_space: ExportColorSpace::Srgb,
            embed_icc_profile: true,
            filename_pattern: "{dateCaptured:YYYYMMDD}_{filenameNoExt}".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            edit_versions_mode: ExportEditVersionsMode::AllVersions,
            watermark_enabled: false,
            watermark_text: "© {year} {creator}".to_string(),
            watermark_image_path: None,
            watermark_scale: 0.18,
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.65,
            check_required_fields: true,
        },
        ExportPreset {
            name: "Web / Social".to_string(),
            format: ExportFormat::Jpeg,
            bit_depth: ExportBitDepth::Bit8,
            jpeg_quality: 82,
            max_long_edge: Some(2048),
            color_space: ExportColorSpace::Srgb,
            embed_icc_profile: true,
            filename_pattern: "{filenameNoExt}_web".to_string(),
            metadata_policy: ExportMetadataPolicy::CopyrightOnly,
            edit_versions_mode: ExportEditVersionsMode::AllVersions,
            watermark_enabled: false,
            watermark_text: "© {year} {creator}".to_string(),
            watermark_image_path: None,
            watermark_scale: 0.18,
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.60,
            check_required_fields: false,
        },
        ExportPreset {
            name: "Client Proof (Watermark)".to_string(),
            format: ExportFormat::Jpeg,
            bit_depth: ExportBitDepth::Bit8,
            jpeg_quality: 80,
            max_long_edge: Some(1600),
            color_space: ExportColorSpace::Srgb,
            embed_icc_profile: true,
            filename_pattern: "{filenameNoExt}_proof".to_string(),
            metadata_policy: ExportMetadataPolicy::CopyrightOnly,
            edit_versions_mode: ExportEditVersionsMode::AllVersions,
            watermark_enabled: true,
            watermark_text: "© {year} {creator}".to_string(),
            watermark_image_path: None,
            watermark_scale: 0.18,
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.72,
            check_required_fields: false,
        },
        ExportPreset {
            name: "Full-Res Archive (16-bit TIFF)".to_string(),
            format: ExportFormat::Tiff,
            bit_depth: ExportBitDepth::Bit16,
            jpeg_quality: 100,
            max_long_edge: None,
            color_space: ExportColorSpace::DisplayP3,
            embed_icc_profile: true,
            filename_pattern: "{filenameNoExt}".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            edit_versions_mode: ExportEditVersionsMode::AllVersions,
            watermark_enabled: false,
            watermark_text: String::new(),
            watermark_image_path: None,
            watermark_scale: 0.18,
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.65,
            check_required_fields: true,
        },
        ExportPreset {
            name: "Full-Res Archive (PNG)".to_string(),
            format: ExportFormat::Png,
            bit_depth: ExportBitDepth::Bit16,
            jpeg_quality: 100,
            max_long_edge: None,
            color_space: ExportColorSpace::DisplayP3,
            embed_icc_profile: true,
            filename_pattern: "{filenameNoExt}".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            edit_versions_mode: ExportEditVersionsMode::AllVersions,
            watermark_enabled: false,
            watermark_text: String::new(),
            watermark_image_path: None,
            watermark_scale: 0.18,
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

/// Snapshot of a single photo used for CSV metadata reports & HTML contact sheets.
#[derive(Debug, Clone)]
pub struct ReportPhotoItem {
    pub path: std::path::PathBuf,
    pub file_name: String,
    pub metadata: PhotoMetadata,
    pub technical: TechnicalMeta,
    pub edits: EditSettings,
    pub uploaded_to: Option<String>,
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Export an RFC 4180 UTF-8 (with BOM for Excel/Numbers) IPTC/EXIF metadata CSV report.
pub fn export_metadata_csv(out_path: &Path, items: &[ReportPhotoItem]) -> Result<usize> {
    let mut out = String::with_capacity(items.len() * 256 + 256);
    out.push('\u{FEFF}');
    out.push_str(
        "Filename,Rating,ColorLabel,Rejected,Headline,Title,Caption,PersonsShown,Keywords,\
         Event,DateCreated,City,Sublocation,Country,Creator,Credit,Source,Copyright,\
         Camera,Lens,FocalLength,Aperture,Shutter,ISO,GPS,DeliveredTo\r\n",
    );

    for item in items {
        let m = &item.metadata;
        let t = &item.technical;
        let date_str = m
            .date_created
            .as_deref()
            .or(t.captured.as_deref())
            .unwrap_or("");
        let gps_str = match (m.gps_latitude.or(t.gps_latitude), m.gps_longitude.or(t.gps_longitude)) {
            (Some(lat), Some(lon)) => format!("{lat:.6}, {lon:.6}"),
            _ => String::new(),
        };
        let iso_str = t.iso.map(|v| v.to_string()).unwrap_or_default();
        let rating_str = m.rating.to_string();
        let rejected_str = if m.rejected { "Yes" } else { "" };
        let color_str = if m.color_label == crate::metadata::ColorLabel::None {
            ""
        } else {
            m.color_label.display_name()
        };
        let persons = m.person_shown.join("; ");
        let keywords = m.keywords.join("; ");
        let creators = m.creators.join("; ");

        let cols: [&str; 26] = [
            &item.file_name,
            &rating_str,
            color_str,
            rejected_str,
            &m.headline,
            &m.title,
            &m.description,
            &persons,
            &keywords,
            &m.event,
            date_str,
            &m.location_created.city,
            &m.location_created.sublocation,
            &m.location_created.country,
            &creators,
            &m.credit,
            &m.source,
            &m.copyright,
            t.camera.as_deref().unwrap_or(""),
            t.lens.as_deref().unwrap_or(""),
            t.focal_length.as_deref().unwrap_or(""),
            t.aperture.as_deref().unwrap_or(""),
            t.shutter.as_deref().unwrap_or(""),
            &iso_str,
            &gps_str,
            item.uploaded_to.as_deref().unwrap_or(""),
        ];
        for (i, col) in cols.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&csv_escape(col));
        }
        out.push_str("\r\n");
    }

    crate::metadata::jpeg::atomic_write(out_path, out.as_bytes())
        .with_context(|| format!("write CSV report {}", out_path.display()))?;
    Ok(items.len())
}

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
    let (chunks, rem) = bytes.as_chunks::<3>();
    for &[b0, b1, b2] in chunks {
        let triple = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((triple >> 18) & 0x3F) as usize]);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize]);
        out.push(TABLE[((triple >> 6) & 0x3F) as usize]);
        out.push(TABLE[(triple & 0x3F) as usize]);
    }
    match rem {
        [b0] => {
            let triple = (*b0 as u32) << 16;
            out.push(TABLE[((triple >> 18) & 0x3F) as usize]);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize]);
            out.push(b'=');
            out.push(b'=');
        }
        [b0, b1] => {
            let triple = ((*b0 as u32) << 16) | ((*b1 as u32) << 8);
            out.push(TABLE[((triple >> 18) & 0x3F) as usize]);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize]);
            out.push(TABLE[((triple >> 6) & 0x3F) as usize]);
            out.push(b'=');
        }
        _ => {}
    }
    // SAFETY: TABLE and '=' are strictly ASCII.
    String::from_utf8(out).unwrap_or_default()
}

/// Export a self-contained dark-mode HTML Contact Sheet with embedded JPEG thumbnails,
/// ratings, color labels, headlines, captions, persons, keywords, and camera EXIF.
pub fn export_html_contact_sheet(
    decoder: &dyn PhotoDecoder,
    out_path: &Path,
    title: &str,
    items: &[ReportPhotoItem],
) -> Result<usize> {
    let cards: String = items
        .par_iter()
        .map(|item| {
            let data_uri = {
                let rgb_opt = if !item.edits.is_identity() {
                    decoder.load_fast_preview(&item.path, 480).ok().and_then(|w| {
                        let (rw, rh, rgb8) = w.linear.render_rgb8_rotated(&item.edits);
                        RgbImage::from_raw(rw, rh, rgb8)
                    })
                } else {
                    decoder
                        .load_preview_dynamic(&item.path, 480)
                        .ok()
                        .map(|d| d.to_rgb8())
                };
                rgb_opt.and_then(|rgb| {
                    let mut jpg = Vec::new();
                    let mut enc = JpegEncoder::new_with_quality(&mut jpg, 80);
                    enc.encode(
                        rgb.as_raw(),
                        rgb.width(),
                        rgb.height(),
                        image::ExtendedColorType::Rgb8,
                    )
                    .ok()?;
                    Some(format!("data:image/jpeg;base64,{}", base64_encode(&jpg)))
                })
            }
            .unwrap_or_default();

            let m = &item.metadata;
            let t = &item.technical;
            let stars = if m.rating > 0 {
                "★".repeat(m.rating as usize)
            } else {
                String::new()
            };
            let color_dot = if m.color_label != crate::metadata::ColorLabel::None {
                format!(
                    "<span class=\"dot\" style=\"background:#{:06x}\" title=\"{}\"></span>",
                    m.color_label.rgb_hex(),
                    html_escape(m.color_label.display_name())
                )
            } else {
                String::new()
            };
            let exif_parts: Vec<String> = [
                t.camera.clone(),
                t.lens.clone(),
                t.focal_length.clone(),
                t.aperture.clone(),
                t.shutter.clone(),
                t.iso.map(|i| format!("ISO {i}")),
            ]
            .into_iter()
            .flatten()
            .collect();
            let exif_line = exif_parts.join(" · ");
            let persons_line = if m.person_shown.is_empty() {
                String::new()
            } else {
                format!(
                    "<div class=\"meta\"><strong>People:</strong> {}</div>",
                    html_escape(&m.person_shown.join(", "))
                )
            };
            let kw_line = if m.keywords.is_empty() {
                String::new()
            } else {
                format!(
                    "<div class=\"meta\"><strong>Keywords:</strong> {}</div>",
                    html_escape(&m.keywords.join(", "))
                )
            };
            let headline_html = if m.headline.trim().is_empty() {
                String::new()
            } else {
                format!("<div class=\"headline\">{}</div>", html_escape(&m.headline))
            };
            let caption_html = if m.description.trim().is_empty() {
                String::new()
            } else {
                format!("<div class=\"caption\">{}</div>", html_escape(&m.description))
            };

            format!(
                "<article class=\"card\">\
                    <div class=\"thumb\">{}</div>\
                    <div class=\"body\">\
                        <div class=\"row\"><span class=\"fname\">{}</span><span class=\"badges\">{color_dot}<span class=\"stars\">{stars}</span></span></div>\
                        {headline_html}{caption_html}{persons_line}{kw_line}\
                        <div class=\"exif\">{}</div>\
                    </div>\
                </article>\n",
                if data_uri.is_empty() {
                    "<div class=\"missing\">Preview unavailable</div>".to_string()
                } else {
                    format!(
                        "<img src=\"{data_uri}\" alt=\"{}\" loading=\"lazy\"/>",
                        html_escape(&item.file_name)
                    )
                },
                html_escape(&item.file_name),
                html_escape(&exif_line),
            )
        })
        .collect::<Vec<String>>()
        .concat();

    let generated = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let html = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\"/>\n\
        <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"/>\n\
        <title>{title_esc} — Contact Sheet</title>\n\
        <style>\n\
        body{{margin:0;background:#111114;color:#e4e4e7;font-family:-apple-system,BlinkMacSystemFont,Segoe UI,Roboto,sans-serif;padding:24px}}\n\
        header{{display:flex;justify-content:space-between;align-items:baseline;border-bottom:1px solid #27272a;padding-bottom:12px;margin-bottom:20px}}\n\
        h1{{margin:0;font-size:18px;font-weight:600}} .sub{{color:#a1a1aa;font-size:12px}}\n\
        .grid{{display:grid;grid-template-columns:repeat(auto-fill,minmax(280px,1fr));gap:16px}}\n\
        .card{{background:#18181c;border:1px solid #2a2a30;border-radius:8px;overflow:hidden;display:flex;flex-direction:column}}\n\
        .thumb{{background:#09090b;height:210px;display:flex;align-items:center;justify-content:center;overflow:hidden}}\n\
        .thumb img{{max-width:100%;max-height:100%;object-fit:contain}}\n\
        .body{{padding:10px 12px;display:flex;flex-direction:column;gap:5px;font-size:12px}}\n\
        .row{{display:flex;justify-content:space-between;align-items:center;gap:8px}}\n\
        .fname{{font-weight:600;color:#fafafa;word-break:break-all}}\n\
        .badges{{display:flex;align-items:center;gap:6px;flex-shrink:0}}\n\
        .dot{{width:9px;height:9px;border-radius:50%;display:inline-block}}\n\
        .stars{{color:#f59e0b;letter-spacing:1px}}\n\
        .headline{{color:#93c5fd;font-weight:600}} .caption{{color:#d4d4d8;line-height:1.4}}\n\
        .meta{{color:#a1a1aa;font-size:11px}} .exif{{color:#71717a;font-size:11px;margin-top:auto;padding-top:4px;border-top:1px solid #232328}}\n\
        @media print{{body{{background:#fff;color:#111}} .card{{background:#fff;border-color:#d4d4d8;break-inside:avoid}} .thumb{{background:#f4f4f5}} .fname,.headline,.caption{{color:#111}}}}\n\
        </style>\n</head>\n<body>\n\
        <header><h1>{title_esc}</h1><span class=\"sub\">{} photo(s) · Generated {generated} · Aagedal Photo Agent</span></header>\n\
        <main class=\"grid\">\n{cards}</main>\n</body>\n</html>\n",
        items.len(),
        title_esc = html_escape(title),
    );

    crate::metadata::jpeg::atomic_write(out_path, html.as_bytes())
        .with_context(|| format!("write HTML contact sheet {}", out_path.display()))?;
    Ok(items.len())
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
            color_space: ExportColorSpace::Srgb,
            embed_icc_profile: true,
            filename_pattern: "{filenameNoExt}_out".to_string(),
            metadata_policy: ExportMetadataPolicy::FullIptcXmp,
            watermark_enabled: true,
            watermark_text: "© {creator}".to_string(),
            watermark_position: WatermarkPosition::BottomRight,
            watermark_opacity: 0.8,
            check_required_fields: true,
            ..ExportPreset::default()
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
                color_space: ExportColorSpace::Srgb,
                embed_icc_profile: true,
                filename_pattern: "{filenameNoExt}".to_string(),
                metadata_policy: ExportMetadataPolicy::FullIptcXmp,
                watermark_enabled: false,
                watermark_text: String::new(),
                watermark_position: WatermarkPosition::BottomRight,
                watermark_opacity: 0.7,
                check_required_fields: false,
                ..ExportPreset::default()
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

    #[test]
    fn csv_report_and_html_contact_sheet_export_cleanly() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_report_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let src = tmp.join("press_01.png");
        RgbImage::from_pixel(120, 80, image::Rgb([40, 100, 180]))
            .save(&src)
            .unwrap();

        let items = vec![ReportPhotoItem {
            path: src,
            file_name: "press_01.png".to_string(),
            metadata: PhotoMetadata {
                headline: "Summit, \"Day 1\"".to_string(),
                description: "Line 1\nLine 2 <verified>".to_string(),
                person_shown: vec!["Ada Lovelace".to_string()],
                keywords: vec!["Oslo".to_string(), "News".to_string()],
                rating: 4,
                color_label: crate::metadata::ColorLabel::Green,
                ..Default::default()
            },
            technical: TechnicalMeta {
                camera: Some("Canon EOS R5".to_string()),
                iso: Some(800),
                ..Default::default()
            },
            edits: EditSettings::default(),
            uploaded_to: Some("Wire Desk FTPS".to_string()),
        }];

        let csv_path = tmp.join("report.csv");
        let n_csv = export_metadata_csv(&csv_path, &items).unwrap();
        assert_eq!(n_csv, 1);
        let csv_text = std::fs::read_to_string(&csv_path).unwrap();
        assert!(csv_text.starts_with('\u{FEFF}'));
        assert!(csv_text.contains("\"Summit, \"\"Day 1\"\"\""));
        assert!(csv_text.contains("Ada Lovelace"));
        assert!(csv_text.contains("Wire Desk FTPS"));

        let html_path = tmp.join("contact_sheet.html");
        let decoder = RawlerDecoder::new();
        let n_html = export_html_contact_sheet(&decoder, &html_path, "Press Assignment", &items)
            .unwrap();
        assert_eq!(n_html, 1);
        let html_text = std::fs::read_to_string(&html_path).unwrap();
        assert!(html_text.contains("data:image/jpeg;base64,"));
        assert!(html_text.contains("&lt;verified&gt;"));
        assert!(html_text.contains("★★★★"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn export_all_named_versions_writes_one_file_per_version() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_export_versions_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("portrait.png");
        RgbImage::from_pixel(32, 32, image::Rgb([110, 120, 130]))
            .save(&src)
            .unwrap();

        let mut edits = EditSettings::default();
        edits.exposure = 0.25;
        edits.save_named_version("Color Print".to_string());
        edits.black_and_white = true;
        edits.save_named_version("BW Wire".to_string());

        let out_dir = tmp.join("out");
        let decoder = RawlerDecoder::new();
        let preset = ExportPreset {
            format: ExportFormat::Jpeg,
            filename_pattern: "{filenameNoExt}".to_string(),
            ..ExportPreset::default()
        };
        let files = export_all_named_versions(
            &decoder,
            &src,
            &out_dir,
            &edits,
            &PhotoMetadata::default(),
            &TechnicalMeta::default(),
            &BTreeMap::new(),
            1,
            &preset,
        )
        .unwrap();
        assert_eq!(files.len(), 2);
        assert!(files[0].is_file());
        assert!(files[1].is_file());
        assert!(
            files[0]
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains("Color_Print")
        );
        assert!(
            files[1]
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains("BW_Wire")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn icc_profile_builder_and_export_embedding_roundtrip_across_formats() {
        use crate::metadata::icc::{
            build_icc_profile, convert_srgb8_to_export_color_space, parse_icc_description,
        };
        use crate::metadata::read_metadata;

        // 1. Verify all 4 ICC profiles generate valid headers and round-trip descriptions
        assert_eq!(
            parse_icc_description(&build_icc_profile(ExportColorSpace::Srgb)).as_deref(),
            Some("sRGB")
        );
        assert_eq!(
            parse_icc_description(&build_icc_profile(ExportColorSpace::DisplayP3)).as_deref(),
            Some("Display P3")
        );
        assert_eq!(
            parse_icc_description(&build_icc_profile(ExportColorSpace::AdobeRgb)).as_deref(),
            Some("Adobe RGB (1998)")
        );
        assert_eq!(
            parse_icc_description(&build_icc_profile(ExportColorSpace::Rec2020)).as_deref(),
            Some("Rec. 2020")
        );

        // 2. Verify wide-gamut conversion keeps neutral gray neutral and adapts pure red inward
        for cs in [
            ExportColorSpace::DisplayP3,
            ExportColorSpace::AdobeRgb,
            ExportColorSpace::Rec2020,
        ] {
            let mut px = [128u8, 128, 128, 255, 0, 0];
            convert_srgb8_to_export_color_space(&mut px, cs);
            assert!(
                (px[0] as i32 - px[1] as i32).abs() <= 1
                    && (px[1] as i32 - px[2] as i32).abs() <= 1,
                "neutral gray drifted in {cs:?}: {:?}",
                &px[0..3]
            );
            assert!(
                px[3] < 255,
                "pure sRGB red should map inside wider gamut {cs:?}: {:?}",
                &px[3..6]
            );
        }

        // 3. End-to-end export with embedded ICC profiles in JPEG, PNG, and TIFF
        let tmp = std::env::temp_dir().join(format!(
            "apa_export_icc_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("source.png");
        RgbImage::from_pixel(32, 32, image::Rgb([220, 60, 40]))
            .save(&src)
            .unwrap();

        let decoder = RawlerDecoder::new();
        let mut meta = PhotoMetadata::default();
        meta.headline = "Color Managed Export".to_string();

        let cases = [
            (
                "out_p3.jpg",
                ExportFormat::Jpeg,
                ExportColorSpace::DisplayP3,
                ExportMetadataPolicy::FullIptcXmp,
                "Display P3",
            ),
            (
                "out_adobe.png",
                ExportFormat::Png,
                ExportColorSpace::AdobeRgb,
                ExportMetadataPolicy::FullIptcXmp,
                "Adobe RGB (1998)",
            ),
            (
                "out_rec2020.tif",
                ExportFormat::Tiff,
                ExportColorSpace::Rec2020,
                ExportMetadataPolicy::FullIptcXmp,
                "Rec. 2020",
            ),
            (
                "out_strip_p3.tif",
                ExportFormat::Tiff,
                ExportColorSpace::DisplayP3,
                ExportMetadataPolicy::StripAll,
                "Display P3",
            ),
        ];

        for (name, fmt, cs, policy, expected_cs) in cases {
            let out_path = tmp.join(name);
            let preset = ExportPreset {
                format: fmt,
                color_space: cs,
                embed_icc_profile: true,
                metadata_policy: policy,
                max_long_edge: None,
                ..ExportPreset::default()
            };
            export_single_photo(
                &decoder,
                &src,
                &out_path,
                &EditSettings::default(),
                &meta,
                &TechnicalMeta::default(),
                &BTreeMap::new(),
                1,
                &preset,
            )
            .unwrap();

            let parsed = read_metadata(&out_path);
            assert_eq!(
                parsed.technical.color_space.as_deref(),
                Some(expected_cs),
                "wrong ICC color_space read back for {name}"
            );
            if policy == ExportMetadataPolicy::FullIptcXmp {
                assert_eq!(parsed.metadata.headline, "Color Managed Export");
            }
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn export_16bit_archival_png_tiff_and_png_logo_watermark_work() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_export_16bit_wm_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let src = tmp.join("grad.png");
        let mut grad = RgbImage::new(128, 128);
        for (x, y, px) in grad.enumerate_pixels_mut() {
            *px = image::Rgb([(x * 2) as u8, (y * 2) as u8, 80]);
        }
        grad.save(&src).unwrap();

        // Create a small RGBA PNG logo watermark
        let logo = tmp.join("logo.png");
        let mut logo_img = image::RgbaImage::from_pixel(32, 16, image::Rgba([255, 255, 255, 220]));
        logo_img.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        logo_img.save(&logo).unwrap();

        let decoder = RawlerDecoder::new();
        let mut meta = PhotoMetadata::default();
        meta.headline = "16-bit Archive".to_string();

        // 16-bit TIFF with Display P3 ICC + PNG logo watermark
        let out_tif = tmp.join("archive16.tif");
        let preset_tif = ExportPreset {
            format: ExportFormat::Tiff,
            bit_depth: ExportBitDepth::Bit16,
            color_space: ExportColorSpace::DisplayP3,
            embed_icc_profile: true,
            max_long_edge: None,
            watermark_enabled: true,
            watermark_image_path: Some(logo.clone()),
            watermark_position: WatermarkPosition::Tiled,
            watermark_opacity: 0.7,
            watermark_scale: 0.2,
            ..ExportPreset::default()
        };
        export_single_photo(
            &decoder,
            &src,
            &out_tif,
            &EditSettings::default(),
            &meta,
            &TechnicalMeta::default(),
            &BTreeMap::new(),
            1,
            &preset_tif,
        )
        .unwrap();

        let decoded_tif = image::open(&out_tif).unwrap();
        assert!(
            matches!(decoded_tif, DynamicImage::ImageRgb16(_)),
            "expected 16-bit TIFF output, got {:?}",
            decoded_tif.color()
        );
        let parsed_tif = read_metadata(&out_tif);
        assert_eq!(parsed_tif.metadata.headline, "16-bit Archive");
        assert_eq!(parsed_tif.technical.color_space.as_deref(), Some("Display P3"));

        // 16-bit PNG with Adobe RGB ICC
        let out_png = tmp.join("archive16.png");
        let preset_png = ExportPreset {
            format: ExportFormat::Png,
            bit_depth: ExportBitDepth::Bit16,
            color_space: ExportColorSpace::AdobeRgb,
            embed_icc_profile: true,
            max_long_edge: None,
            ..ExportPreset::default()
        };
        export_single_photo(
            &decoder,
            &src,
            &out_png,
            &EditSettings::default(),
            &meta,
            &TechnicalMeta::default(),
            &BTreeMap::new(),
            1,
            &preset_png,
        )
        .unwrap();
        let decoded_png = image::open(&out_png).unwrap();
        assert!(
            matches!(decoded_png, DynamicImage::ImageRgb16(_)),
            "expected 16-bit PNG output, got {:?}",
            decoded_png.color()
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn edited_folder_backup_discovers_copies_verifies_and_cancels() {
        let tmp = std::env::temp_dir().join("apa_backup_edited_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let src_dir = tmp.join("shoot");
        let dst_dir = tmp.join("backup_drive");
        std::fs::create_dir_all(src_dir.join("Edited_JPEG")).unwrap();
        std::fs::create_dir_all(src_dir.join("Signed_Wire")).unwrap();
        std::fs::create_dir_all(src_dir.join("Uploaded")).unwrap();
        std::fs::create_dir_all(src_dir.join(".photo_metadata")).unwrap();
        std::fs::create_dir_all(src_dir.join(".face_data")).unwrap();
        std::fs::create_dir_all(src_dir.join("IgnoreMe")).unwrap();

        std::fs::write(src_dir.join("Edited_JPEG/A.jpg"), b"jpeg-bytes-12345").unwrap();
        std::fs::write(src_dir.join("Signed_Wire/A_signed.jpg"), b"signed-bytes").unwrap();
        std::fs::write(src_dir.join("Uploaded/A.jpg"), b"uploaded-bytes").unwrap();
        std::fs::write(src_dir.join(".photo_metadata/mission.json"), b"{}").unwrap();
        std::fs::write(src_dir.join(".face_data/faces.json"), b"[]").unwrap();
        std::fs::write(src_dir.join("IMG_001.xmp"), b"<xmp/>").unwrap();
        std::fs::write(src_dir.join("IMG_001.NEF"), b"raw-ignored").unwrap();
        std::fs::write(src_dir.join("IgnoreMe/foo.txt"), b"skip").unwrap();

        let disc = discover_edited_folder_backup(&src_dir, None);
        assert_eq!(disc.total_files, 6);
        assert_eq!(disc.groups.len(), 6);

        let jobs = build_backup_copy_jobs(&disc, &src_dir, &dst_dir);
        assert_eq!(jobs.len(), 6);

        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut updates = 0usize;
        let res = run_edited_folder_backup(&jobs, true, &cancel, |_, _| updates += 1);
        assert!(!res.cancelled);
        assert_eq!(res.copied_files, 6);
        assert_eq!(res.verified_files, 6);
        assert_eq!(res.failed_files, 0);
        assert_eq!(updates, 6);
        assert!(dst_dir.join("Edited_JPEG/A.jpg").is_file());
        assert!(dst_dir.join("IMG_001.xmp").is_file());
        assert!(!dst_dir.join("IMG_001.NEF").exists());

        // Pre-cancelled run stops immediately
        let dst_dir2 = tmp.join("backup_cancelled");
        let jobs2 = build_backup_copy_jobs(&disc, &src_dir, &dst_dir2);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let res2 = run_edited_folder_backup(&jobs2, true, &cancel, |_, _| {});
        assert!(res2.cancelled);
        assert_eq!(res2.copied_files, 0);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn advanced_export_preview_estimates_size_and_decodes_encoded_comparison() {
        let mut pixels = vec![0.0f32; 64 * 48 * 3];
        for y in 0..48 {
            for x in 0..64 {
                let o = (y * 64 + x) * 3;
                pixels[o] = ((x * 19 + y * 7) % 64) as f32 / 64.0;
                pixels[o + 1] = ((x * 5 + y * 23) % 64) as f32 / 64.0;
                pixels[o + 2] = ((x * 13 + y * 11) % 64) as f32 / 64.0;
            }
        }
        let lin = LinearImage {
            width: 64,
            height: 48,
            pixels,
        };
        let low_q = ExportPreset {
            format: ExportFormat::Jpeg,
            jpeg_quality: 35,
            max_long_edge: None,
            ..Default::default()
        };
        let high_q = ExportPreset {
            format: ExportFormat::Jpeg,
            jpeg_quality: 96,
            max_long_edge: None,
            ..Default::default()
        };
        let p_low = generate_advanced_export_preview(&lin, &EditSettings::default(), &low_q).unwrap();
        let p_high = generate_advanced_export_preview(&lin, &EditSettings::default(), &high_q).unwrap();
        assert_eq!(p_low.width, 64);
        assert_eq!(p_low.height, 48);
        assert_eq!(p_low.ref_bgra.len(), 64 * 48 * 4);
        assert_eq!(p_low.encoded_bgra.len(), 64 * 48 * 4);
        assert!(
            p_high.estimated_bytes > p_low.estimated_bytes,
            "quality 96 ({}) should produce larger JPEG than quality 35 ({})",
            p_high.estimated_bytes,
            p_low.estimated_bytes
        );
    }
}

// =============================================================================
// Backup Edited Files Service (matching SwiftUI EditedFolderBackupService)
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupFolderKind {
    EditedRender,
    SignedRender,
    UploadedRender,
    MetadataSidecars,
    FaceData,
    XmpSidecars,
}

impl BackupFolderKind {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::EditedRender => "Edited Renders",
            Self::SignedRender => "Signed Renders",
            Self::UploadedRender => "Uploaded Renders",
            Self::MetadataSidecars => "Metadata Sidecars",
            Self::FaceData => "Face Data",
            Self::XmpSidecars => "XMP Sidecars",
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct DiscoveredBackupGroup {
    pub source_path: PathBuf,
    pub relative_path: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub kind: BackupFolderKind,
    pub explicit_files: Option<Vec<PathBuf>>,
}

#[derive(Debug, Clone, Default)]
pub struct BackupDiscoveryResult {
    pub groups: Vec<DiscoveredBackupGroup>,
    pub total_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct BackupCopyJob {
    pub src: PathBuf,
    pub dst: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct BackupRunResult {
    pub copied_files: usize,
    pub verified_files: usize,
    pub failed_files: usize,
    pub cancelled: bool,
    pub total_bytes: u64,
}

fn dir_stats_recursive(dir: &Path) -> (usize, u64) {
    let mut count = 0usize;
    let mut bytes = 0u64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    for ent in entries.flatten() {
        let p = ent.path();
        if let Ok(md) = ent.metadata() {
            if md.is_dir() {
                let (c, b) = dir_stats_recursive(&p);
                count += c;
                bytes += b;
            } else if md.is_file() {
                count += 1;
                bytes += md.len();
            }
        }
    }
    (count, bytes)
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect_files_recursive(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

/// Scan a working folder for edited/rendered outputs (`Edited_*`, `Signed_*`, `Edited/`,
/// `Uploaded/`, optional custom export subfolder), `.photo_metadata/`, `.face_data/`, and `*.xmp`.
pub fn discover_edited_folder_backup(
    folder: &Path,
    custom_export_subfolder: Option<&str>,
) -> BackupDiscoveryResult {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return BackupDiscoveryResult::default();
    };
    let custom_top = custom_export_subfolder
        .map(|s| s.trim().trim_matches('/'))
        .filter(|s| !s.is_empty())
        .and_then(|s| s.split('/').next());

    let mut groups = Vec::new();
    let mut xmp_files = Vec::new();

    for ent in entries.flatten() {
        let path = ent.path();
        let Ok(md) = ent.metadata() else { continue };
        let name = ent.file_name().to_string_lossy().to_string();
        if md.is_file() {
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
            {
                xmp_files.push(path);
            }
            continue;
        }
        if !md.is_dir() {
            continue;
        }
        let kind = if name.starts_with("Edited_")
            || name == "Edited"
            || custom_top.is_some_and(|c| c == name)
        {
            Some(BackupFolderKind::EditedRender)
        } else if name.starts_with("Signed_") {
            Some(BackupFolderKind::SignedRender)
        } else if name == "Uploaded" {
            Some(BackupFolderKind::UploadedRender)
        } else if name == ".photo_metadata" {
            Some(BackupFolderKind::MetadataSidecars)
        } else if name == ".face_data" {
            Some(BackupFolderKind::FaceData)
        } else {
            None
        };
        if let Some(k) = kind {
            let (file_count, total_bytes) = dir_stats_recursive(&path);
            if file_count > 0 {
                groups.push(DiscoveredBackupGroup {
                    source_path: path,
                    relative_path: name,
                    file_count,
                    total_bytes,
                    kind: k,
                    explicit_files: None,
                });
            }
        }
    }

    if !xmp_files.is_empty() {
        xmp_files.sort();
        let total_bytes: u64 = xmp_files
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
            .sum();
        groups.push(DiscoveredBackupGroup {
            source_path: folder.to_path_buf(),
            relative_path: "*.xmp".to_string(),
            file_count: xmp_files.len(),
            total_bytes,
            kind: BackupFolderKind::XmpSidecars,
            explicit_files: Some(xmp_files),
        });
    }

    groups.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    let total_files = groups.iter().map(|g| g.file_count).sum();
    let total_bytes = groups.iter().map(|g| g.total_bytes).sum();
    BackupDiscoveryResult {
        groups,
        total_files,
        total_bytes,
    }
}

pub fn build_backup_copy_jobs(
    discovery: &BackupDiscoveryResult,
    source_root: &Path,
    dest_root: &Path,
) -> Vec<BackupCopyJob> {
    let mut jobs = Vec::new();
    for g in &discovery.groups {
        if let Some(ref files) = g.explicit_files {
            for f in files {
                if let Ok(rel) = f.strip_prefix(source_root) {
                    jobs.push(BackupCopyJob {
                        src: f.clone(),
                        dst: dest_root.join(rel),
                    });
                }
            }
        } else {
            let mut files = Vec::new();
            collect_files_recursive(&g.source_path, &mut files);
            for f in files {
                if let Ok(rel) = f.strip_prefix(source_root).map(PathBuf::from) {
                    jobs.push(BackupCopyJob {
                        src: f,
                        dst: dest_root.join(rel),
                    });
                }
            }
        }
    }
    jobs
}

pub fn run_edited_folder_backup(
    jobs: &[BackupCopyJob],
    verify_sha256: bool,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> BackupRunResult {
    let mut res = BackupRunResult::default();
    let total = jobs.len();
    for (idx, job) in jobs.iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            res.cancelled = true;
            break;
        }
        let copy_ok = (|| -> Result<u64> {
            if let Some(parent) = job.dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let bytes = std::fs::copy(&job.src, &job.dst)?;
            if verify_sha256 {
                let h_src = crate::ingest::sha256_file(&job.src)?;
                let h_dst = crate::ingest::sha256_file(&job.dst)?;
                if h_src != h_dst {
                    let _ = std::fs::remove_file(&job.dst);
                    return Err(anyhow!("SHA-256 mismatch after backup copy"));
                }
            }
            Ok(bytes)
        })();
        match copy_ok {
            Ok(bytes) => {
                res.copied_files += 1;
                if verify_sha256 {
                    res.verified_files += 1;
                }
                res.total_bytes += bytes;
            }
            Err(_) => {
                res.failed_files += 1;
            }
        }
        on_progress(idx + 1, total);
    }
    res
}

// =============================================================================
// Advanced Export Live Split-Loupe Preview & Real-Time File-Size Estimation
// =============================================================================

#[derive(Debug, Clone)]
pub struct ExportPreviewResult {
    pub ref_bgra: Vec<u8>,
    pub encoded_bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub estimated_bytes: u64,
    pub full_width: u32,
    pub full_height: u32,
}

/// Render an in-memory reference + actually encoded round-trip comparison for Advanced Export
/// Split-Loupe inspection and real-time file-size estimation.
pub fn generate_advanced_export_preview(
    linear: &LinearImage,
    settings: &EditSettings,
    preset: &ExportPreset,
) -> Result<ExportPreviewResult> {
    let (w, h, mut rgb8) = linear.render_rgb8_rotated(settings);
    crate::metadata::icc::convert_srgb8_to_export_color_space(&mut rgb8, preset.color_space);
    let mut dyn_img = DynamicImage::ImageRgb8(
        ImageBuffer::from_raw(w, h, rgb8)
            .ok_or_else(|| anyhow!("construct export preview RGB buffer"))?,
    );
    if let Some(max_edge) = preset.max_long_edge
        && dyn_img.width().max(dyn_img.height()) > max_edge
    {
        dyn_img = dyn_img.resize(max_edge, max_edge, image::imageops::FilterType::Lanczos3);
    }
    let full_width = dyn_img.width();
    let full_height = dyn_img.height();

    // Encode in-memory to the target format/quality to get real byte size & real compression artifacts
    let mut encoded_bytes = Vec::new();
    match preset.format {
        ExportFormat::Jpeg => {
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut encoded_bytes,
                preset.jpeg_quality.clamp(1, 100),
            );
            enc.encode_image(&dyn_img.to_rgb8())?;
        }
        ExportFormat::Png => {
            let mut cursor = std::io::Cursor::new(&mut encoded_bytes);
            dyn_img.write_to(&mut cursor, image::ImageFormat::Png)?;
        }
        ExportFormat::Tiff => {
            let mut cursor = std::io::Cursor::new(&mut encoded_bytes);
            dyn_img.write_to(&mut cursor, image::ImageFormat::Tiff)?;
        }
    }
    let estimated_bytes = encoded_bytes.len() as u64;
    let decoded_enc = image::load_from_memory(&encoded_bytes)?.to_rgb8();
    let ref_rgb = dyn_img.to_rgb8();

    let to_bgra = |rgb: &ImageBuffer<image::Rgb<u8>, Vec<u8>>| -> Vec<u8> {
        let mut out = vec![0u8; (rgb.width() * rgb.height() * 4) as usize];
        for (dst, src) in out.chunks_exact_mut(4).zip(rgb.as_raw().chunks_exact(3)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
        out
    };

    Ok(ExportPreviewResult {
        ref_bgra: to_bgra(&ref_rgb),
        encoded_bgra: to_bgra(&decoded_enc),
        width: full_width,
        height: full_height,
        estimated_bytes,
        full_width,
        full_height,
    })
}
