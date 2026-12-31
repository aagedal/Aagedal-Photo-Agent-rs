//! HDR delivery renditions: the HDR branch of SwiftUI's deadline delivery.
//!
//! SwiftUI marks each delivery item HDR when its source is a native HDR photo
//! (`ImageFile.isNativeHDR`, from `SupportedImageFormats.isHDR(url:)`) and then renders it with
//! the profile's HDR export settings (`EditedImageRenderer.renderHDRFormat`). Staged delivery
//! supports two HDR carriers (`DeliveryStagingProductionCapabilities.supportedHDRFormats`):
//!
//! - `jpegGainMap`: an Adaptive HDR JPEG with an ISO 21496-1 gain map, authored by ImageIO
//!   (`writeHDRGainMapJPEG`). macOS only, so other platforms don't advertise it.
//! - `tiff16bit`: half-float, linear-light TIFF in the target gamut (`.RGBAh` in
//!   `hdrLinearColorSpace`).
//!
//! HDR gamuts are sRGB, Display P3 and Rec. 2020; Adobe RGB has no extended-linear destination.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::delivery_plan::ExportSnapshot;
use crate::edits::{EditSettings, LinearImage};
use crate::metadata::icc::ExportColorSpace;
use crate::metadata::{PhotoMetadata, TechnicalMeta};

/// `DeliveryStagingProductionCapabilities.supportedHDRGamuts`.
pub const HDR_GAMUTS: [&str; 3] = ["sRGB", "displayP3", "rec2020"];

/// `DeliveryStagingProductionCapabilities.supportedHDRFormats`, limited to what this platform
/// can author.
pub fn supported_hdr_formats() -> Vec<String> {
    let mut formats = Vec::new();
    if gain_map_jpeg_available() {
        formats.push("jpegGainMap".to_string());
    }
    formats.push("tiff16bit".to_string());
    formats
}

/// Whether `jpegGainMap` can be written here (ImageIO's ISO gain-map encoder, macOS 15+).
pub fn gain_map_jpeg_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::gain_map_encoder_available()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// The target primaries of an HDR gamut raw value.
pub fn gamut_color_space(gamut: &str) -> Option<ExportColorSpace> {
    match gamut {
        "sRGB" => Some(ExportColorSpace::Srgb),
        "displayP3" => Some(ExportColorSpace::DisplayP3),
        "rec2020" => Some(ExportColorSpace::Rec2020),
        _ => None,
    }
}

// MARK: - Source classification

/// SwiftUI `SupportedImageFormats.isHDR(url:)`: a PQ/HLG profile, or an Apple/ISO gain map.
pub fn source_is_native_hdr(path: &Path) -> bool {
    if is_jxl(path) {
        return jxl_is_hdr(path);
    }
    #[cfg(target_os = "macos")]
    {
        macos::is_hdr(path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        // Without ImageIO, trust only the unambiguous gain-map signatures (a bare MPF is
        // also used for ordinary multi-picture JPEGs).
        gain_map_container_hint(path, &STRONG_GAIN_MAP_SIGNATURES)
    }
}

fn is_jxl(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jxl"))
}

fn jxl_is_hdr(path: &Path) -> bool {
    let Ok(image) = jxl_oxide::JxlImage::builder().open(path) else { return false };
    let meta = &image.image_header().metadata;
    matches!(&meta.colour_encoding, jxl_oxide::color::ColourEncoding::Enum(e) if e.is_hdr())
        || meta.tone_mapping.intensity_target > 260.0
}

/// SwiftUI's `gainMapSignatures`.
pub const GAIN_MAP_SIGNATURES: [&[u8]; 6] = [
    b"AMPF",
    b"MPF\0",
    b"urn:iso:std:iso:ts:21496",
    b"HDRGainMap",
    b"hdrgainmap",
    b"tmap",
];

#[cfg_attr(target_os = "macos", allow(dead_code))]
const STRONG_GAIN_MAP_SIGNATURES: [&[u8]; 3] = [b"urn:iso:std:iso:ts:21496", b"HDRGainMap", b"hdrgainmap"];

/// SwiftUI `heifGainMapHintPrefixLimit`.
const HEIF_HINT_PREFIX_LIMIT: u64 = 1_048_576;

/// SwiftUI `gainMapContainerHintProbe`: bounded reads only. JPEGs are walked segment by
/// segment up to SOS (at most 4 KB of each APP payload); HEIF reads its first megabyte.
pub fn gain_map_container_hint(path: &Path, signatures: &[&[u8]]) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let is_jpeg = matches!(ext.as_str(), "jpg" | "jpeg" | "jpe" | "jfif");
    if !is_jpeg && ext != "heic" && ext != "heif" {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let contains = |hay: &[u8]| signatures.iter().any(|s| hay.windows(s.len()).any(|w| w == *s));
    if !is_jpeg {
        let mut prefix = Vec::new();
        if file.by_ref().take(HEIF_HINT_PREFIX_LIMIT).read_to_end(&mut prefix).is_err() {
            return false;
        }
        return contains(&prefix);
    }
    let Ok(size) = file.metadata().map(|m| m.len()) else { return false };
    let mut head = [0u8; 2];
    if size < 4 || file.read_exact(&mut head).is_err() || head != [0xFF, 0xD8] {
        return false;
    }
    let mut offset: u64 = 2;
    let mut byte = [0u8; 1];
    loop {
        if file.seek(SeekFrom::Start(offset)).is_err() {
            return false;
        }
        // Skip fill bytes.
        loop {
            if file.read_exact(&mut byte).is_err() {
                return false;
            }
            offset += 1;
            if byte[0] != 0xFF {
                break;
            }
        }
        let marker = byte[0];
        if marker == 0xDA || marker == 0xD9 {
            return false;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        let mut len = [0u8; 2];
        if file.read_exact(&mut len).is_err() {
            return false;
        }
        let length = u64::from(u16::from_be_bytes(len));
        if length < 2 || offset + length > size {
            return false;
        }
        if (0xE0..=0xEF).contains(&marker) {
            let take = (length - 2).min(4096) as usize;
            let mut payload = vec![0u8; take];
            if file.read_exact(&mut payload).is_err() {
                return false;
            }
            if contains(&payload) {
                return true;
            }
        }
        offset += length;
    }
}

// MARK: - Rendering

/// The edited image in linear light with HDR headroom intact, privacy redactions and
/// Anonymizer masks applied, limited to `max_edge` (SwiftUI `limitedForExport`).
pub fn render_hdr_linear(full: &LinearImage, settings: &EditSettings, max_edge: Option<u32>) -> LinearImage {
    let (_, _, _, lin) = full.render_with_linear_output(settings, None, false, true, false);
    let mut lin = match max_edge {
        Some(limit) if lin.width.max(lin.height) > limit && limit > 0 => resize_linear(&lin, limit),
        _ => lin,
    };
    apply_watermarks_linear(&mut lin, settings);
    lin
}

/// Composites the photo's Develop watermark layers onto a linear HDR image, as SwiftUI's
/// edit pipeline does for HDR output. The 8-bit watermark renderer is run over black and over
/// white; the two results give each pixel's coverage and colour, which are blended in linear
/// light at SDR white (1.0), so watermarks look as they do in the SDR rendition.
pub fn apply_watermarks_linear(lin: &mut LinearImage, settings: &EditSettings) {
    if !settings.watermarks.iter().any(|w| w.enabled) {
        return;
    }
    let (w, h) = (lin.width as usize, lin.height as usize);
    if w == 0 || h == 0 || lin.pixels.len() != w * h * 3 {
        return;
    }
    let crop = (!settings.crop.is_full()).then_some(settings.crop);
    let mut over_black = vec![0u8; w * h * 4];
    let mut over_white = vec![255u8; w * h * 4];
    for px in over_black.chunks_exact_mut(4) {
        px[3] = 255;
    }
    crate::edits::apply_watermark_layers_bgra(&mut over_black, w, h, &settings.watermarks, crop);
    crate::edits::apply_watermark_layers_bgra(&mut over_white, w, h, &settings.watermarks, crop);
    let to_linear = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    for (i, (b, wh)) in over_black
        .chunks_exact(4)
        .zip(over_white.chunks_exact(4))
        .enumerate()
    {
        // BGRA → RGB channel order.
        let channels = [(b[2], wh[2]), (b[1], wh[1]), (b[0], wh[0])];
        let alpha = channels
            .iter()
            .map(|&(lo, hi)| 1.0 - (f32::from(hi) - f32::from(lo)) / 255.0)
            .sum::<f32>()
            / 3.0;
        if alpha <= 0.002 {
            continue;
        }
        let alpha = alpha.min(1.0);
        let o = i * 3;
        for (c, &(lo, _)) in channels.iter().enumerate() {
            let colour = to_linear((f32::from(lo) / 255.0 / alpha).clamp(0.0, 1.0));
            let v = lin.pixels[o + c];
            lin.pixels[o + c] = v * (1.0 - alpha) + colour * alpha;
        }
    }
}

fn resize_linear(lin: &LinearImage, limit: u32) -> LinearImage {
    use image::{ImageBuffer, Rgb, imageops};
    let longest = lin.width.max(lin.height) as f64;
    let scale = f64::from(limit) / longest;
    let w = ((f64::from(lin.width) * scale).round() as u32).max(1);
    let h = ((f64::from(lin.height) * scale).round() as u32).max(1);
    let Some(buf) = ImageBuffer::<Rgb<f32>, Vec<f32>>::from_raw(lin.width, lin.height, lin.pixels.clone())
    else {
        return LinearImage::new(lin.width, lin.height, lin.pixels.clone());
    };
    let resized = imageops::resize(&buf, w, h, imageops::FilterType::CatmullRom);
    let mut pixels = resized.into_raw();
    // Bicubic ringing must not produce negative light.
    for v in &mut pixels {
        *v = if v.is_finite() { v.max(0.0) } else { 0.0 };
    }
    LinearImage::new(w, h, pixels)
}

/// Linear sRGB-primaries pixels → linear `target`-primaries pixels, finite and non-negative.
pub fn to_target_linear(pixels: &[f32], target: ExportColorSpace) -> Vec<f32> {
    let m = crate::metadata::icc::linear_srgb_to_target_matrix(target);
    let mut out = Vec::with_capacity(pixels.len());
    for px in pixels.chunks_exact(3) {
        let clean = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        let (r, g, b) = (clean(px[0]), clean(px[1]), clean(px[2]));
        for row in &m {
            out.push((row[0] * r + row[1] * g + row[2] * b).max(0.0));
        }
    }
    out
}

/// The brightest channel relative to SDR white, at least 1 (SwiftUI `contentHeadroom`).
pub fn content_headroom(pixels: &[f32]) -> f32 {
    pixels
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(1.0f32, f32::max)
        .min(64.0)
}

/// IEEE 754 binary32 → binary16 bits, round-to-nearest-even, saturating to ±65504.
pub fn f32_to_f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;
    if exp == 0xFF {
        return sign | if mant != 0 { 0x7E00 } else { 0x7C00 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1F {
        return sign | 0x7BFF; // saturate at the largest finite half
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = mant | 0x0080_0000;
        let shift = (14 - e) as u32;
        let half = m >> shift;
        let rem = m & ((1 << shift) - 1);
        let mid = 1 << (shift - 1);
        let rounded = if rem > mid || (rem == mid && half & 1 == 1) { half + 1 } else { half };
        return sign | rounded as u16;
    }
    let half = ((e as u32) << 10) | (mant >> 13);
    let rem = mant & 0x1FFF;
    let rounded = if rem > 0x1000 || (rem == 0x1000 && half & 1 == 1) { half + 1 } else { half };
    if rounded >= 0x7C00 {
        return sign | 0x7BFF;
    }
    sign | rounded as u16
}

/// TIFF colour type for 16-bit IEEE floating point RGB.
struct Rgb16Float;

impl tiff::encoder::colortype::ColorType for Rgb16Float {
    type Inner = u16;
    const TIFF_VALUE: tiff::tags::PhotometricInterpretation = tiff::tags::PhotometricInterpretation::RGB;
    const BITS_PER_SAMPLE: &'static [u16] = &[16, 16, 16];
    const SAMPLE_FORMAT: &'static [tiff::tags::SampleFormat] = &[tiff::tags::SampleFormat::IEEEFP; 3];
    fn horizontal_predict(row: &[u16], result: &mut Vec<u16>) {
        result.extend_from_slice(row);
    }
}

/// A half-float RGB TIFF (SwiftUI's `.tiff16bit`), compressed as `exportTIFFCompression` says.
pub fn encode_half_float_tiff(width: u32, height: u32, rgb: &[f32], compression: &str) -> Result<Vec<u8>> {
    use tiff::encoder::{Compression, TiffEncoder};
    if rgb.len() != width as usize * height as usize * 3 {
        bail!("HDR TIFF buffer size mismatch");
    }
    let halves: Vec<u16> = rgb.iter().map(|&v| f32_to_f16_bits(v)).collect();
    let compression = match compression {
        "lzw" => Compression::Lzw,
        "zip" => Compression::Deflate(tiff::encoder::DeflateLevel::default()),
        _ => Compression::Uncompressed,
    };
    let mut cursor = std::io::Cursor::new(Vec::new());
    TiffEncoder::new(&mut cursor)
        .map_err(|e| anyhow!("create HDR TIFF encoder: {e}"))?
        .with_compression(compression)
        .write_image::<Rgb16Float>(width, height, &halves)
        .map_err(|e| anyhow!("encode HDR TIFF: {e}"))?;
    Ok(cursor.into_inner())
}

/// Renders and writes one HDR delivery rendition with the plan's resolved metadata. Returns
/// the output pixel size.
#[allow(clippy::too_many_arguments)]
pub fn write_hdr_rendition(
    full: &LinearImage,
    source: &Path,
    out: &Path,
    settings: &EditSettings,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    sequence_index: usize,
    export: &ExportSnapshot,
) -> Result<(u32, u32)> {
    let gamut = gamut_color_space(&export.hdr_gamut)
        .ok_or_else(|| anyhow!(crate::tr!("The staged delivery does not support the HDR gamut %@.", export.hdr_gamut)))?;
    let mut resolved = meta.clone();
    crate::templates::resolve_metadata_in_place(&mut resolved, source, tech, &BTreeMap::new(), sequence_index);
    let lin = render_hdr_linear(full, settings, export.maximum_dimension());
    let (w, h) = (lin.width, lin.height);
    if w == 0 || h == 0 {
        bail!(crate::tr!("The HDR rendition is empty."));
    }
    let target = to_target_linear(&lin.pixels, gamut);
    let baked = (!settings.is_identity()).then_some(settings);
    let opts = crate::metadata::xmp::XmpExportOptions {
        creator_tool: Some("Aagedal Photo Agent Rust"),
        baked_edits: baked,
        strip_redaction_regions: settings.has_active_redactions(),
        normalize_orientation: true,
    };
    let bytes = match export.hdr_format.as_str() {
        "tiff16bit" => {
            let tiff = encode_half_float_tiff(w, h, &target, &export.tiff_compression)?;
            let icc = crate::metadata::icc::build_linear_icc_profile(gamut, linear_profile_name(gamut));
            let tiff = crate::metadata::tiff::rewrite_export_tiff_bytes_with_icc(&tiff, &resolved, tech, &opts, Some(&icc))
                .context("embed metadata in the HDR TIFF")?;
            let verified = crate::metadata::tiff::parse_tiff_bytes(&tiff).context("verify the HDR TIFF")?;
            crate::metadata::verify_written_metadata(&resolved, &verified.metadata)
                .context("verify the HDR TIFF metadata")?;
            tiff
        }
        "jpegGainMap" => {
            #[cfg(target_os = "macos")]
            {
                let encoded = macos::encode_gain_map_jpeg(w, h, &target, gamut, export.hdr_quality, content_headroom(&target))?;
                let with_meta = embed_jpeg_metadata(&encoded, &resolved, tech, &opts)?;
                let verified = crate::metadata::jpeg::parse_jpeg_bytes(&with_meta).context("verify the HDR JPEG")?;
                crate::metadata::verify_written_metadata(&resolved, &verified.metadata)
                    .context("verify the HDR JPEG metadata")?;
                with_meta
            }
            #[cfg(not(target_os = "macos"))]
            {
                bail!(crate::tr!("HDR gain-map JPEG delivery needs macOS."))
            }
        }
        other => bail!(crate::tr!("The staged delivery metadata contract is not yet supported for HDR %@.", other)),
    };
    crate::metadata::jpeg::atomic_write(out, &bytes).with_context(|| format!("write {}", out.display()))?;
    Ok((w, h))
}

fn linear_profile_name(gamut: ExportColorSpace) -> &'static str {
    match gamut {
        ExportColorSpace::DisplayP3 => "Display P3 Linear",
        ExportColorSpace::Rec2020 => "Rec. 2020 Linear",
        _ => "sRGB Linear",
    }
}

/// Embeds EXIF, XMP and IPTC in a gain-map JPEG's primary image and keeps the Multi-Picture
/// index pointing at the gain map.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn embed_jpeg_metadata(
    jpeg: &[u8],
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    opts: &crate::metadata::xmp::XmpExportOptions<'_>,
) -> Result<Vec<u8>> {
    let stripped = strip_primary_exif(jpeg);
    let exif = crate::metadata::exif::build_exif_app1(tech, Some(meta), 1);
    let with_exif = crate::metadata::jpeg::inject_jpeg_exif_app1(&stripped, &exif);
    let rewritten = crate::metadata::jpeg::rewrite_export_jpeg_bytes(&with_exif, meta, opts)?;
    fixup_mpf(jpeg, &rewritten)
}

/// Header segments of the primary JPEG, as (segment start, marker, payload range), up to SOS.
fn header_segments(bytes: &[u8]) -> Vec<(usize, u8, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return out;
    }
    let mut pos = 2;
    while pos + 4 <= bytes.len() && bytes[pos] == 0xFF {
        let marker = bytes[pos + 1];
        if marker == 0xDA || marker == 0xD9 || marker == 0xFF {
            break;
        }
        let len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > bytes.len() {
            break;
        }
        out.push((pos, marker, pos + 4..pos + 2 + len));
        pos += 2 + len;
    }
    out
}

/// Drops the encoder's own EXIF APP1 so the normalised EXIF replaces it.
fn strip_primary_exif(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for (start, marker, payload) in header_segments(bytes).into_iter().rev() {
        if marker == 0xE1 && bytes[payload.clone()].starts_with(b"Exif\0\0") {
            out.drain(start..payload.end);
        }
    }
    out
}

/// Position of the MP header (the TIFF header after `MPF\0`) in the primary image.
fn mpf_header(bytes: &[u8]) -> Option<usize> {
    header_segments(bytes)
        .into_iter()
        .find(|(_, m, p)| *m == 0xE2 && bytes[p.clone()].starts_with(b"MPF\0"))
        .map(|(_, _, p)| p.start + 4)
}

/// Rewriting the primary image's header moves the gain map. MP entry offsets are relative to
/// the MP header, so shift them by how far the image data moved relative to that header, and
/// grow the primary image's size by the bytes added.
pub fn fixup_mpf(original: &[u8], rewritten: &[u8]) -> Result<Vec<u8>> {
    let mut out = rewritten.to_vec();
    let (Some(old_hdr), Some(new_hdr)) = (mpf_header(original), mpf_header(rewritten)) else {
        return Ok(out);
    };
    let delta_total = rewritten.len() as i64 - original.len() as i64;
    let delta_header = new_hdr as i64 - old_hdr as i64;
    let little = match out.get(new_hdr..new_hdr + 2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => bail!("corrupt MPF header"),
    };
    let rd32 = |b: &[u8], at: usize| -> Option<u32> {
        let s: [u8; 4] = b.get(at..at + 4)?.try_into().ok()?;
        Some(if little { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) })
    };
    let rd16 = |b: &[u8], at: usize| -> Option<u16> {
        let s: [u8; 2] = b.get(at..at + 2)?.try_into().ok()?;
        Some(if little { u16::from_le_bytes(s) } else { u16::from_be_bytes(s) })
    };
    let wr32 = |b: &mut [u8], at: usize, v: u32| {
        let s = if little { v.to_le_bytes() } else { v.to_be_bytes() };
        b[at..at + 4].copy_from_slice(&s);
    };
    let ifd = new_hdr + rd32(&out, new_hdr + 4).ok_or_else(|| anyhow!("corrupt MPF"))? as usize;
    let count = rd16(&out, ifd).ok_or_else(|| anyhow!("corrupt MPF"))? as usize;
    for i in 0..count {
        let entry = ifd + 2 + i * 12;
        if rd16(&out, entry) != Some(0xB002) {
            continue;
        }
        let bytes = rd32(&out, entry + 4).ok_or_else(|| anyhow!("corrupt MPF"))? as usize;
        let table = new_hdr + rd32(&out, entry + 8).ok_or_else(|| anyhow!("corrupt MPF"))? as usize;
        for image in 0..bytes / 16 {
            let at = table + image * 16;
            let size = rd32(&out, at + 4).ok_or_else(|| anyhow!("corrupt MPF"))?;
            let offset = rd32(&out, at + 8).ok_or_else(|| anyhow!("corrupt MPF"))?;
            if image == 0 {
                wr32(&mut out, at + 4, (i64::from(size) + delta_total).max(0) as u32);
            } else if offset != 0 {
                wr32(&mut out, at + 8, (i64::from(offset) + delta_total - delta_header).max(0) as u32);
            }
        }
    }
    Ok(out)
}

// MARK: - macOS ImageIO

#[cfg(target_os = "macos")]
mod macos {
    use super::ExportColorSpace;
    use anyhow::{Result, anyhow, bail};
    use std::ffi::{CStr, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    type Ref = *mut c_void;
    const RTLD_DEFAULT: Ref = (-2isize) as Ref;
    const UTF8: u32 = 0x0800_0100;

    unsafe extern "C" {
        fn dlsym(handle: Ref, symbol: *const c_char) -> Ref;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: Ref);
        fn CFURLCreateFromFileSystemRepresentation(a: Ref, buf: *const u8, len: isize, dir: u8) -> Ref;
        fn CFDictionaryCreate(
            a: Ref,
            keys: *const *const c_void,
            values: *const *const c_void,
            n: isize,
            kcb: *const c_void,
            vcb: *const c_void,
        ) -> Ref;
        fn CFDictionaryGetValue(d: Ref, key: *const c_void) -> Ref;
        fn CFNumberCreate(a: Ref, ty: isize, value: *const c_void) -> Ref;
        fn CFStringCreateWithCString(a: Ref, s: *const c_char, enc: u32) -> Ref;
        fn CFStringGetCString(s: Ref, buf: *mut c_char, size: isize, enc: u32) -> u8;
        fn CFGetTypeID(cf: Ref) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFDataCreateMutable(a: Ref, cap: isize) -> Ref;
        fn CFDataCreate(a: Ref, bytes: *const u8, len: isize) -> Ref;
        fn CFDataGetLength(d: Ref) -> isize;
        fn CFDataGetBytePtr(d: Ref) -> *const u8;
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageSourceCreateWithURL(url: Ref, opts: Ref) -> Ref;
        fn CGImageSourceCopyPropertiesAtIndex(src: Ref, i: usize, opts: Ref) -> Ref;
        fn CGImageSourceCopyAuxiliaryDataInfoAtIndex(src: Ref, i: usize, ty: Ref) -> Ref;
        fn CGImageDestinationCreateWithData(data: Ref, ty: Ref, count: usize, opts: Ref) -> Ref;
        fn CGImageDestinationAddImage(dest: Ref, image: Ref, props: Ref);
        fn CGImageDestinationFinalize(dest: Ref) -> u8;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGColorSpaceCreateWithName(name: Ref) -> Ref;
        fn CGColorSpaceRelease(cs: Ref);
        fn CGDataProviderCreateWithCFData(data: Ref) -> Ref;
        fn CGDataProviderRelease(p: Ref);
        fn CGImageCreate(
            w: usize,
            h: usize,
            bpc: usize,
            bpp: usize,
            bpr: usize,
            cs: Ref,
            info: u32,
            provider: Ref,
            decode: *const f64,
            interpolate: bool,
            intent: i32,
        ) -> Ref;
        fn CGImageRelease(image: Ref);
    }

    unsafe fn cf_const(name: &CStr) -> Ref {
        let sym = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
        if sym.is_null() { ptr::null_mut() } else { unsafe { *(sym as *const Ref) } }
    }

    unsafe fn sym(name: &CStr) -> *const c_void {
        unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) as *const c_void }
    }

    unsafe fn dict(pairs: &[(Ref, Ref)]) -> Ref {
        let keys: Vec<*const c_void> = pairs.iter().map(|p| p.0 as *const c_void).collect();
        let vals: Vec<*const c_void> = pairs.iter().map(|p| p.1 as *const c_void).collect();
        unsafe {
            CFDictionaryCreate(
                ptr::null_mut(),
                keys.as_ptr(),
                vals.as_ptr(),
                keys.len() as isize,
                sym(c"kCFTypeDictionaryKeyCallBacks"),
                sym(c"kCFTypeDictionaryValueCallBacks"),
            )
        }
    }

    pub fn gain_map_encoder_available() -> bool {
        unsafe {
            !cf_const(c"kCGImageDestinationEncodeToISOGainmap").is_null()
                && !cf_const(c"kCGImageDestinationEncodeRequest").is_null()
        }
    }

    fn profile_name_is_hdr(name: &str) -> bool {
        let lowered = name.to_lowercase();
        if lowered.contains("pq") || lowered.contains("hlg") {
            return true;
        }
        if (name.contains("nclc") || name.contains("nclx"))
            && let Some(open) = name.find('(')
            && let Some(close) = name[open..].find(')')
        {
            let codes: Vec<i64> = name[open + 1..open + close]
                .split(',')
                .filter_map(|c| c.trim().parse().ok())
                .collect();
            if codes.len() >= 2 && matches!(codes[1], 16 | 18) {
                return true;
            }
        }
        false
    }

    /// SwiftUI `SupportedImageFormats.isHDR(url:)`.
    pub fn is_hdr(path: &Path) -> bool {
        let bytes = path.as_os_str().as_bytes();
        if bytes.is_empty() {
            return false;
        }
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(ptr::null_mut(), bytes.as_ptr(), bytes.len() as isize, 0);
            if url.is_null() {
                return false;
            }
            let src = CGImageSourceCreateWithURL(url, ptr::null_mut());
            CFRelease(url);
            if src.is_null() {
                return false;
            }
            let mut hdr = false;
            let props = CGImageSourceCopyPropertiesAtIndex(src, 0, ptr::null_mut());
            if !props.is_null() {
                let key = cf_const(c"kCGImagePropertyProfileName");
                if !key.is_null() {
                    let value = CFDictionaryGetValue(props, key as *const c_void);
                    if !value.is_null() && CFGetTypeID(value) == CFStringGetTypeID() {
                        let mut buf = [0 as c_char; 512];
                        if CFStringGetCString(value, buf.as_mut_ptr(), buf.len() as isize, UTF8) != 0 {
                            let name = CStr::from_ptr(buf.as_ptr()).to_string_lossy();
                            hdr = profile_name_is_hdr(&name);
                        }
                    }
                }
                CFRelease(props);
            }
            if !hdr && super::gain_map_container_hint(path, &super::GAIN_MAP_SIGNATURES) {
                for name in [c"kCGImageAuxiliaryDataTypeISOGainMap", c"kCGImageAuxiliaryDataTypeHDRGainMap"] {
                    let ty = cf_const(name);
                    if ty.is_null() {
                        continue;
                    }
                    let info = CGImageSourceCopyAuxiliaryDataInfoAtIndex(src, 0, ty);
                    if !info.is_null() {
                        CFRelease(info);
                        hdr = true;
                        break;
                    }
                }
            }
            CFRelease(src);
            hdr
        }
    }

    fn extended_linear_name(gamut: ExportColorSpace) -> &'static CStr {
        match gamut {
            ExportColorSpace::DisplayP3 => c"kCGColorSpaceExtendedLinearDisplayP3",
            ExportColorSpace::Rec2020 => c"kCGColorSpaceExtendedLinearITUR_2020",
            _ => c"kCGColorSpaceExtendedLinearSRGB",
        }
    }

    /// SwiftUI `writeHDRGainMapJPEG`: a half-float, extended-linear image stamped with its
    /// content headroom, encoded by ImageIO into an SDR base plus an ISO gain map.
    pub fn encode_gain_map_jpeg(
        width: u32,
        height: u32,
        rgb: &[f32],
        gamut: ExportColorSpace,
        quality: f64,
        headroom: f32,
    ) -> Result<Vec<u8>> {
        if !gain_map_encoder_available() {
            bail!(crate::tr!("This macOS version can't write gain-map JPEGs."));
        }
        let (w, h) = (width as usize, height as usize);
        if rgb.len() != w * h * 3 {
            bail!("HDR JPEG buffer size mismatch");
        }
        let mut rgba = Vec::with_capacity(w * h * 4 * 2);
        for px in rgb.chunks_exact(3) {
            for v in [px[0], px[1], px[2], 1.0] {
                rgba.extend_from_slice(&super::f32_to_f16_bits(v).to_le_bytes());
            }
        }
        unsafe {
            let name = cf_const(extended_linear_name(gamut));
            if name.is_null() {
                bail!("extended-linear colour space unavailable");
            }
            let cs = CGColorSpaceCreateWithName(name);
            if cs.is_null() {
                bail!("extended-linear colour space unavailable");
            }
            let data = CFDataCreate(ptr::null_mut(), rgba.as_ptr(), rgba.len() as isize);
            let provider = CGDataProviderCreateWithCFData(data);
            CFRelease(data);
            // kCGImageAlphaPremultipliedLast | kCGBitmapFloatComponents | kCGBitmapByteOrder16Little
            let info: u32 = 1 | (1 << 8) | (1 << 12);
            let image = CGImageCreate(w, h, 16, 64, w * 8, cs, info, provider, ptr::null(), false, 0);
            CGDataProviderRelease(provider);
            CGColorSpaceRelease(cs);
            if image.is_null() {
                bail!("could not create the HDR image");
            }
            type WithHeadroom = unsafe extern "C" fn(f32, Ref) -> Ref;
            let stamp = sym(c"CGImageCreateCopyWithContentHeadroom");
            let tagged = if stamp.is_null() {
                ptr::null_mut()
            } else {
                let f: WithHeadroom = std::mem::transmute(stamp);
                f(headroom.max(1.0), image)
            };
            let source_image = if tagged.is_null() { image } else { tagged };

            let out = CFDataCreateMutable(ptr::null_mut(), 0);
            let ty = CFStringCreateWithCString(ptr::null_mut(), c"public.jpeg".as_ptr(), UTF8);
            let dest = CGImageDestinationCreateWithData(out, ty, 1, ptr::null_mut());
            CFRelease(ty);
            if dest.is_null() {
                if !tagged.is_null() {
                    CGImageRelease(tagged);
                }
                CGImageRelease(image);
                CFRelease(out);
                bail!("could not create the JPEG destination");
            }
            let q = quality.clamp(0.0, 1.0);
            let quality_num = CFNumberCreate(ptr::null_mut(), 6, &q as *const f64 as *const c_void);
            let one: i32 = 1;
            let orientation = CFNumberCreate(ptr::null_mut(), 3, &one as *const i32 as *const c_void);
            let options = dict(&[(
                cf_const(c"kCGImageDestinationEncodeBaseIsSDR"),
                cf_const(c"kCFBooleanFalse"),
            )]);
            let props = dict(&[
                (cf_const(c"kCGImageDestinationLossyCompressionQuality"), quality_num),
                (cf_const(c"kCGImagePropertyOrientation"), orientation),
                (
                    cf_const(c"kCGImageDestinationEncodeRequest"),
                    cf_const(c"kCGImageDestinationEncodeToISOGainmap"),
                ),
                (cf_const(c"kCGImageDestinationEncodeRequestOptions"), options),
            ]);
            CGImageDestinationAddImage(dest, source_image, props);
            let ok = CGImageDestinationFinalize(dest) != 0;
            CFRelease(props);
            CFRelease(options);
            CFRelease(quality_num);
            CFRelease(orientation);
            CFRelease(dest);
            if !tagged.is_null() {
                CGImageRelease(tagged);
            }
            CGImageRelease(image);
            let result = if ok {
                let len = CFDataGetLength(out) as usize;
                let p = CFDataGetBytePtr(out);
                Ok(std::slice::from_raw_parts(p, len).to_vec())
            } else {
                Err(anyhow!("ImageIO could not encode the gain-map JPEG"))
            };
            CFRelease(out);
            result
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn profile_names() {
            assert!(super::profile_name_is_hdr("ITUR_2100_PQ"));
            assert!(super::profile_name_is_hdr("QuickTime 'nclc' Video (9,18,9)"));
            assert!(!super::profile_name_is_hdr("QuickTime 'nclc' Video (1,1,1)"));
            assert!(!super::profile_name_is_hdr("Display P3"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_renditions_carry_the_develop_watermark() {
        let (w, h) = (256u32, 192u32);
        // A bright HDR scene (2× SDR white) with a dark band at the bottom.
        let mut pixels = vec![2.0f32; (w * h * 3) as usize];
        for y in (h * 3 / 4)..h {
            for x in 0..w {
                let o = ((y * w + x) * 3) as usize;
                pixels[o..o + 3].copy_from_slice(&[0.02, 0.02, 0.02]);
            }
        }
        let plain = LinearImage::new(w, h, pixels.clone());
        let mut marked = LinearImage::new(w, h, pixels);
        let settings = EditSettings {
            watermarks: vec![crate::edits::WatermarkLayer {
                text: "HDR TEST".into(),
                opacity: 1.0,
                ..Default::default()
            }],
            ..Default::default()
        };
        apply_watermarks_linear(&mut marked, &settings);
        let changed = plain
            .pixels
            .iter()
            .zip(&marked.pixels)
            .filter(|(a, b)| (*a - *b).abs() > 1e-4)
            .count();
        assert!(changed > 0, "the watermark should change some pixels");
        // Untouched pixels keep their HDR values; watermark pixels stay finite and in range.
        assert!(marked.pixels.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 2.0));
        assert!(changed < marked.pixels.len() / 4, "only the watermark area changes");

        // Disabled watermarks leave the image alone.
        let mut off = LinearImage::new(w, h, plain.pixels.clone());
        let mut disabled = settings.clone();
        disabled.watermarks[0].enabled = false;
        apply_watermarks_linear(&mut off, &disabled);
        assert_eq!(off.pixels, plain.pixels);
    }

    #[test]
    fn half_float_conversion() {
        assert_eq!(f32_to_f16_bits(0.0), 0);
        assert_eq!(f32_to_f16_bits(1.0), 0x3C00);
        assert_eq!(f32_to_f16_bits(2.0), 0x4000);
        assert_eq!(f32_to_f16_bits(-2.0), 0xC000);
        assert_eq!(f32_to_f16_bits(0.5), 0x3800);
        assert_eq!(f32_to_f16_bits(65504.0), 0x7BFF);
        assert_eq!(f32_to_f16_bits(1.0e6), 0x7BFF);
        assert_eq!(f32_to_f16_bits(f32::NAN) & 0x7C00, 0x7C00);
        // Smallest subnormal half.
        assert_eq!(f32_to_f16_bits(5.960_464_5e-8), 1);
    }

    #[test]
    fn half_float_tiff_reads_back() {
        let rgb = vec![0.0, 0.5, 1.0, 2.0, 4.0, 8.0];
        for compression in ["none", "lzw", "zip"] {
            let bytes = encode_half_float_tiff(2, 1, &rgb, compression).unwrap();
            let mut dec = tiff::decoder::Decoder::new(std::io::Cursor::new(bytes)).unwrap();
            assert_eq!(dec.colortype().unwrap(), tiff::ColorType::RGB(16));
            let format = dec.get_tag_u32_vec(tiff::tags::Tag::SampleFormat).unwrap();
            assert_eq!(format, vec![3, 3, 3]);
        }
    }

    #[test]
    fn target_gamut_keeps_headroom() {
        let out = to_target_linear(&[2.0, 2.0, 2.0, -1.0, f32::NAN, 0.5], ExportColorSpace::DisplayP3);
        assert!((out[0] - 2.0).abs() < 1e-4 && (out[2] - 2.0).abs() < 1e-4);
        assert!(out[3..].iter().all(|v| *v >= 0.0 && v.is_finite()));
        assert_eq!(content_headroom(&out), out[0].max(1.0));
    }

    #[test]
    fn gamuts_match_swiftui() {
        assert!(gamut_color_space("adobeRGB").is_none());
        for g in HDR_GAMUTS {
            assert!(gamut_color_space(g).is_some());
        }
        assert!(supported_hdr_formats().contains(&"tiff16bit".to_string()));
    }

    /// A minimal two-image MPF JPEG: primary with an MPF APP2, then a second JPEG.
    fn mpf_fixture() -> Vec<u8> {
        let second = vec![0xFF, 0xD8, 0xFF, 0xD9];
        let mut mpf = Vec::new();
        mpf.extend_from_slice(b"MPF\0");
        let hdr = mpf.len();
        mpf.extend_from_slice(b"II*\0");
        mpf.extend_from_slice(&8u32.to_le_bytes());
        mpf.extend_from_slice(&1u16.to_le_bytes()); // one tag
        mpf.extend_from_slice(&0xB002u16.to_le_bytes());
        mpf.extend_from_slice(&7u16.to_le_bytes());
        mpf.extend_from_slice(&32u32.to_le_bytes());
        let table_off = (mpf.len() - hdr + 4 + 4) as u32; // after this value and next-IFD
        mpf.extend_from_slice(&table_off.to_le_bytes());
        mpf.extend_from_slice(&0u32.to_le_bytes());
        let table = mpf.len();
        mpf.extend_from_slice(&[0u8; 32]);
        let mut primary = vec![0xFF, 0xD8];
        primary.extend_from_slice(&[0xFF, 0xE2]);
        primary.extend_from_slice(&((mpf.len() + 2) as u16).to_be_bytes());
        let mpf_at = primary.len();
        primary.extend_from_slice(&mpf);
        primary.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0x11, 0x22, 0xFF, 0xD9]);
        let hdr_abs = mpf_at + hdr;
        let primary_len = primary.len() as u32;
        let t = mpf_at + table;
        primary[t + 4..t + 8].copy_from_slice(&primary_len.to_le_bytes());
        primary[t + 16 + 4..t + 16 + 8].copy_from_slice(&(second.len() as u32).to_le_bytes());
        let off = primary_len - hdr_abs as u32;
        primary[t + 16 + 8..t + 16 + 12].copy_from_slice(&off.to_le_bytes());
        primary.extend_from_slice(&second);
        primary
    }

    fn second_image_offset(bytes: &[u8]) -> (usize, u32) {
        let hdr = mpf_header(bytes).unwrap();
        let ifd = hdr + u32::from_le_bytes(bytes[hdr + 4..hdr + 8].try_into().unwrap()) as usize;
        let table = hdr + u32::from_le_bytes(bytes[ifd + 10..ifd + 14].try_into().unwrap()) as usize;
        let size0 = u32::from_le_bytes(bytes[table + 4..table + 8].try_into().unwrap());
        let off = u32::from_le_bytes(bytes[table + 24..table + 28].try_into().unwrap());
        (hdr + off as usize, size0)
    }

    #[test]
    fn mpf_offsets_follow_inserted_metadata() {
        let original = mpf_fixture();
        let (second, size0) = second_image_offset(&original);
        assert_eq!(&original[second..second + 2], &[0xFF, 0xD8]);
        assert_eq!(size0 as usize, second);

        let meta = PhotoMetadata { headline: "Gain map".into(), ..Default::default() };
        let opts = crate::metadata::xmp::XmpExportOptions {
            creator_tool: Some("test"),
            baked_edits: None,
            strip_redaction_regions: false,
            normalize_orientation: true,
        };
        let out = embed_jpeg_metadata(&original, &meta, &TechnicalMeta::default(), &opts).unwrap();
        assert!(out.len() > original.len());
        let (second, size0) = second_image_offset(&out);
        assert_eq!(&out[second..second + 4], &[0xFF, 0xD8, 0xFF, 0xD9]);
        assert_eq!(size0 as usize, second);
        let parsed = crate::metadata::jpeg::parse_jpeg_bytes(&out).unwrap();
        assert_eq!(parsed.metadata.headline, "Gain map");
    }

    #[test]
    fn hint_reads_jpeg_segments_only() {
        let dir = crate::test_support::TempDir::new("hdr_delivery");
        let p = dir.path().join("a.jpg");
        std::fs::write(&p, mpf_fixture()).unwrap();
        assert!(gain_map_container_hint(&p, &GAIN_MAP_SIGNATURES));
        assert!(!gain_map_container_hint(&p, &STRONG_GAIN_MAP_SIGNATURES));
        let q = dir.path().join("b.png");
        std::fs::write(&q, b"MPF\0").unwrap();
        assert!(!gain_map_container_hint(&q, &GAIN_MAP_SIGNATURES));
    }

    #[test]
    fn hdr_tiff_rendition_keeps_headroom_and_metadata() {
        let (w, h) = (40u32, 20u32);
        let pixels: Vec<f32> = (0..w * h).flat_map(|i| {
            let v = 3.0 * i as f32 / (w * h) as f32;
            [v, v, v]
        }).collect();
        let full = LinearImage::new(w, h, pixels);
        let dir = crate::test_support::TempDir::new("hdr_tiff");
        let out = dir.path().join("out.tif");
        let src = dir.path().join("src.jxl");
        let meta = PhotoMetadata { headline: "HDR TIFF".into(), ..Default::default() };
        let export = ExportSnapshot {
            sdr_format: "jpeg".into(),
            sdr_quality: 0.9,
            sdr_gamut: "sRGB".into(),
            hdr_format: "tiff16bit".into(),
            hdr_quality: 0.97,
            hdr_gamut: "displayP3".into(),
            tiff_compression: "lzw".into(),
            resolution_limit: "original".into(),
            maximum_output_byte_count: None,
        };
        let (ow, oh) = write_hdr_rendition(
            &full, &src, &out, &EditSettings::default(), &meta, &TechnicalMeta::default(), 1, &export,
        )
        .unwrap();
        assert_eq!((ow, oh), (w, h));
        assert_eq!(crate::metadata::read_metadata(&out).metadata.headline, "HDR TIFF");
        let mut dec = tiff::decoder::Decoder::new(std::fs::File::open(&out).unwrap()).unwrap();
        assert_eq!(dec.colortype().unwrap(), tiff::ColorType::RGB(16));
        assert!(dec.get_tag_u8_vec(tiff::tags::Tag::Unknown(34675)).is_ok(), "ICC profile missing");
        let mut adobe = export.clone();
        adobe.hdr_gamut = "adobeRGB".into();
        assert!(write_hdr_rendition(
            &full, &src, &out, &EditSettings::default(), &meta, &TechnicalMeta::default(), 1, &adobe,
        )
        .is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn gain_map_jpeg_is_native_hdr() {
        if !gain_map_jpeg_available() {
            return;
        }
        let (w, h) = (64u32, 48u32);
        let mut rgb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v = (x as f32 / w as f32) * 4.0 + (y as f32 / h as f32) * 0.1;
                rgb.extend_from_slice(&[v, v * 0.8, v * 0.6]);
            }
        }
        let jpeg = macos::encode_gain_map_jpeg(w, h, &rgb, ExportColorSpace::DisplayP3, 0.9, content_headroom(&rgb)).unwrap();
        let meta = PhotoMetadata { headline: "HDR".into(), ..Default::default() };
        let opts = crate::metadata::xmp::XmpExportOptions {
            creator_tool: Some("test"),
            baked_edits: None,
            strip_redaction_regions: false,
            normalize_orientation: true,
        };
        let out = embed_jpeg_metadata(&jpeg, &meta, &TechnicalMeta::default(), &opts).unwrap();
        let dir = crate::test_support::TempDir::new("hdr_delivery");
        let p = dir.path().join("hdr.jpg");
        std::fs::write(&p, &out).unwrap();
        assert!(source_is_native_hdr(&p), "gain map lost after the metadata rewrite");
        assert_eq!(crate::metadata::read_metadata(&p).metadata.headline, "HDR");
    }
}
