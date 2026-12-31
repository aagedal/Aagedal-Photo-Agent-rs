use crate::edits::{LinearImage, RawDecodeProfile};
use anyhow::{Context, Result, anyhow};
use image::{DynamicImage, ImageBuffer, RgbImage, Rgba};
use jxl_oxide::{EnumColourEncoding, JxlImage, RenderingIntent};
use rawler::Orientation;
use rawler::decoders::{RawDecodeParams, RawMetadata, supported_extensions};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::rawsource::RawSource;
use rayon::prelude::*;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Metadata summary displayed in Browser and Edit views.
#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct PhotoMeta {
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<u32>,
    pub shutter: Option<String>,
    pub aperture: Option<String>,
    pub focal_length: Option<String>,
    pub orig_width: u32,
    pub orig_height: u32,
    pub is_raw: bool,
    pub is_hdr: bool,
    pub format_label: String,
}

impl PhotoMeta {
    #[allow(dead_code)]
    pub fn exif_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(fl) = &self.focal_length {
            parts.push(fl.clone());
        }
        if let Some(ap) = &self.aperture {
            parts.push(ap.clone());
        }
        if let Some(sh) = &self.shutter {
            parts.push(sh.clone());
        }
        if let Some(iso) = self.iso {
            parts.push(format!("ISO {iso}"));
        }
        parts.join("  •  ")
    }
}

/// Decoded thumbnail in BGRA8 ready for GPUI `RenderImage`.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct DecodedThumbnail {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub elapsed_ms: f32,
    pub source_kind: &'static str,
}

/// Decoded working image for interactive non-destructive editing.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct DecodedWorking {
    pub linear: LinearImage,
    pub meta: PhotoMeta,
    pub unpack_ms: f32,
    pub develop_ms: f32,
    pub downscale_ms: f32,
    pub total_ms: f32,
    pub backend: &'static str,
}

/// An entry in the Browser grid.
#[derive(Debug, Clone)]
pub struct PhotoEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub extension: String,
    pub is_raw: bool,
    pub file_size_bytes: u64,
    /// Unix timestamp (seconds) from filesystem creation or modification time (for "Date Added" sorting).
    pub date_added_secs: i64,
}

/// Decoder abstraction so `RawlerDecoder` (pure Rust) and future backends
/// can be swapped or benchmarked cleanly.
#[allow(dead_code)]
pub trait PhotoDecoder: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn load_thumbnail(&self, path: &Path, max_edge: u32) -> Result<DecodedThumbnail>;
    fn load_preview_dynamic(&self, path: &Path, max_edge: u32) -> Result<DynamicImage>;
    fn load_fast_preview(&self, path: &Path, max_edge: u32) -> Result<DecodedWorking>;
    fn load_linear_working(&self, path: &Path, max_edge: u32) -> Result<DecodedWorking>;
    fn load_linear_working_with_profile(
        &self,
        path: &Path,
        max_edge: u32,
        profile: RawDecodeProfile,
    ) -> Result<DecodedWorking> {
        let mut working = self.load_linear_working(path, max_edge)?;
        if working.meta.is_raw && profile == RawDecodeProfile::Camera {
            RawDecodeProfile::apply_camera_profile_to_linear(&mut working.linear);
        }
        Ok(working)
    }
    fn load_linear_full(&self, path: &Path) -> Result<LinearImage>;
    fn load_linear_full_with_profile(
        &self,
        path: &Path,
        profile: RawDecodeProfile,
    ) -> Result<LinearImage> {
        let mut lin = self.load_linear_full(path)?;
        if is_raw_path(path) && profile == RawDecodeProfile::Camera {
            RawDecodeProfile::apply_camera_profile_to_linear(&mut lin);
        }
        Ok(lin)
    }
}

/// Pure-Rust decoder backed by `rawler` (RAW), `jxl-oxide` (JPEG XL), and `image` (JPEG/PNG/TIFF/WebP).
#[derive(Debug, Default, Clone)]
pub struct RawlerDecoder;

impl RawlerDecoder {
    pub fn new() -> Self {
        Self
    }

    fn linear_develop_pipeline() -> RawDevelop {
        RawDevelop::new_with(&[
            ProcessingStep::Rescale,
            ProcessingStep::Demosaic,
            ProcessingStep::FujiRotate,
            ProcessingStep::CropActiveArea,
            ProcessingStep::WhiteBalance,
            ProcessingStep::Calibrate,
            ProcessingStep::CropDefault,
        ])
    }
}

/// Progressive prefix sizes (in bytes) attempted before reading an entire RAW file
/// when extracting embedded JPEG previews or thumbnails.
const RAW_PREFIX_STEPS: [usize; 4] = [256 * 1024, 1024 * 1024, 4 * 1024 * 1024, 16 * 1024 * 1024];

/// Result of extracting an embedded preview/thumbnail from a RAW container.
struct EmbeddedRawResult {
    image: DynamicImage,
    kind: &'static str,
    metadata: Option<RawMetadata>,
}

/// Incrementally read a growing prefix of `path` and invoke `try_slice(buf, is_eof)` until it
/// returns `Some(T)` or the prefix limit is exhausted. Never re-reads earlier bytes from disk.
fn read_progressive_prefix<T>(
    path: &Path,
    steps: &[usize],
    mut try_slice: impl FnMut(&[u8], bool) -> Option<T>,
) -> Option<T> {
    let mut file = std::fs::File::open(path).ok()?;
    let file_len = file.metadata().ok().map(|m| m.len() as usize);
    let mut buf: Vec<u8> = Vec::with_capacity(steps.first().copied().unwrap_or(256 * 1024));
    let mut hit_eof = false;

    for &target_len in steps {
        if buf.len() < target_len && !hit_eof {
            let need = target_len - buf.len();
            let read_n = (&mut file)
                .take(need as u64)
                .read_to_end(&mut buf)
                .ok()?;
            if read_n < need || file_len.is_some_and(|fl| buf.len() >= fl) {
                hit_eof = true;
            }
        }
        if buf.is_empty() {
            return None;
        }
        if let Some(found) = try_slice(&buf, hit_eof) {
            return Some(found);
        }
        if hit_eof {
            return None;
        }
    }
    None
}

/// Extract an embedded JPEG preview/thumbnail from a RAW file by progressively reading only
/// its leading prefix bytes first (256 KB -> 1 MB -> 4 MB -> 16 MB), avoiding reading the
/// 30-100 MB sensor payload on SD cards, NAS mounts, and large RAW folders.
fn extract_raw_embedded_from_source(
    rawsource: &RawSource,
    prefer_full: bool,
    allow_tiny_thumb: bool,
) -> Option<EmbeddedRawResult> {
    let decoder = rawler::get_decoder(rawsource).ok()?;
    let params = RawDecodeParams::default();
    let md = decoder.raw_metadata(rawsource, &params).ok();
    let orientation = md
        .as_ref()
        .and_then(|m| m.exif.orientation)
        .map(Orientation::from_u16)
        .unwrap_or(Orientation::Normal);

    let embedded = if prefer_full {
        decoder
            .preview_image(rawsource, &params)
            .ok()
            .flatten()
            .map(|img| (img, "embedded-preview"))
            .or_else(|| {
                decoder
                    .full_image(rawsource, &params)
                    .ok()
                    .flatten()
                    .map(|img| (img, "embedded-full"))
            })
            .or_else(|| {
                allow_tiny_thumb
                    .then(|| {
                        decoder
                            .thumbnail_image(rawsource, &params)
                            .ok()
                            .flatten()
                            .map(|img| (img, "embedded-thumb"))
                    })
                    .flatten()
            })
    } else {
        decoder
            .preview_image(rawsource, &params)
            .ok()
            .flatten()
            .map(|img| (img, "embedded-preview"))
            .or_else(|| {
                allow_tiny_thumb
                    .then(|| {
                        decoder
                            .thumbnail_image(rawsource, &params)
                            .ok()
                            .flatten()
                            .map(|img| (img, "embedded-thumb"))
                    })
                    .flatten()
            })
            .or_else(|| {
                decoder
                    .full_image(rawsource, &params)
                    .ok()
                    .flatten()
                    .map(|img| (img, "embedded-full"))
            })
    };

    let (img, kind) = embedded?;
    let oriented = apply_orientation_dynamic(img, orientation);
    Some(EmbeddedRawResult {
        image: oriented,
        kind,
        metadata: md,
    })
}

fn extract_raw_embedded_prefix(
    path: &Path,
    prefer_full: bool,
    max_edge: u32,
) -> Option<EmbeddedRawResult> {
    let mut saw_full_file = false;
    if let Some(hit) = read_progressive_prefix(path, &RAW_PREFIX_STEPS, |slice, is_eof| {
        if is_eof {
            saw_full_file = true;
        }
        // On partial prefixes, only accept a tiny 160x120 EXIF thumb if max_edge is tiny;
        // otherwise keep growing the prefix so we find the crisp preview_image first.
        let allow_thumb = is_eof || max_edge <= 240;
        catch_unwind(AssertUnwindSafe(|| {
            let source = RawSource::new_from_slice(slice);
            let mut res = extract_raw_embedded_from_source(&source, prefer_full, allow_thumb)?;
            if !is_eof {
                res.kind = match res.kind {
                    "embedded-preview" => "prefix-preview",
                    "embedded-full" => "prefix-full",
                    "embedded-thumb" => "prefix-thumb",
                    other => other,
                };
            }
            Some(res)
        }))
        .ok()
        .flatten()
    }) {
        return Some(hit);
    }

    if saw_full_file {
        return None;
    }

    // Fallback: full file read when the preview lives past 16 MB
    let rawsource = RawSource::new(path).ok()?;
    extract_raw_embedded_from_source(&rawsource, prefer_full, true)
}

impl PhotoDecoder for RawlerDecoder {
    fn backend_name(&self) -> &'static str {
        "rawler + jxl-oxide (pure Rust)"
    }

    fn load_preview_dynamic(&self, path: &Path, max_edge: u32) -> Result<DynamicImage> {
        if is_raw_path(path) {
            if crate::metadata::cr3::is_cr3_path(path)
                && let Some((oriented, _)) = decode_cr3_embedded(path, false)
            {
                return Ok(resize_dynamic_max_edge(&oriented, max_edge));
            }
            if let Some(embedded) = extract_raw_embedded_prefix(path, false, max_edge) {
                return Ok(resize_dynamic_max_edge(&embedded.image, max_edge));
            }

            let working = self.load_linear_working(path, max_edge)?;
            let rgb = working
                .linear
                .render_rgb8(&crate::edits::EditSettings::default());
            let buf = RgbImage::from_raw(working.linear.width, working.linear.height, rgb)
                .ok_or_else(|| anyhow!("build preview rgb"))?;
            return Ok(DynamicImage::ImageRgb8(buf));
        }

        if is_jxl_path(path) {
            let img = decode_jxl_dynamic(path)?;
            return Ok(resize_dynamic_max_edge(&img, max_edge));
        }

        #[cfg(target_os = "macos")]
        if is_macos_imageio_only_path(path)
            && let Some((lin, is_hdr)) = macos_imageio::decode_imageio_hdr_linear(path, max_edge)
        {
            let mut settings = crate::edits::EditSettings::default();
            if is_hdr {
                settings.hdr_enabled = true;
            }
            let rgb = lin.render_rgb8(&settings);
            let buf = RgbImage::from_raw(lin.width, lin.height, rgb)
                .ok_or_else(|| anyhow!("build imageio rgb"))?;
            return Ok(DynamicImage::ImageRgb8(buf));
        }

        if is_view_only_path(path) {
            let img = decode_psd_composite(path)?;
            return Ok(resize_dynamic_max_edge(&img, max_edge));
        }

        let img = open_oriented_raster(path)?;
        Ok(resize_dynamic_max_edge(&img, max_edge))
    }

    fn load_thumbnail(&self, path: &Path, max_edge: u32) -> Result<DecodedThumbnail> {
        let start = Instant::now();
        if is_view_only_path(path) {
            let img = decode_psd_composite(path)?;
            let resized = resize_dynamic_max_edge(&img, max_edge);
            let (w, h, bgra) = dynamic_to_bgra8(&resized);
            return Ok(DecodedThumbnail {
                width: w,
                height: h,
                bgra,
                elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
                source_kind: "psd-composite",
            });
        }
        if is_raw_path(path) {
            // Fast-path CR3 ISOBMFF box reader (works for ALL Canon CR3 cameras including EOS R1,
            // and skips reading the 30MB+ sensor payload).
            if crate::metadata::cr3::is_cr3_path(path)
                && let Some((oriented, kind)) = decode_cr3_embedded(path, false)
            {
                let resized = resize_dynamic_max_edge(&oriented, max_edge);
                let (w, h, bgra) = dynamic_to_bgra8(&resized);
                return Ok(DecodedThumbnail {
                    width: w,
                    height: h,
                    bgra,
                    elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
                    source_kind: kind,
                });
            }

            if let Some(embedded) = extract_raw_embedded_prefix(path, false, max_edge) {
                let resized = resize_dynamic_max_edge(&embedded.image, max_edge);
                let (w, h, bgra) = dynamic_to_bgra8(&resized);
                return Ok(DecodedThumbnail {
                    width: w,
                    height: h,
                    bgra,
                    elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
                    source_kind: embedded.kind,
                });
            }

            let working = self.load_linear_working(path, max_edge)?;
            let bgra = working
                .linear
                .render_bgra8(&crate::edits::EditSettings::default());
            return Ok(DecodedThumbnail {
                width: working.linear.width,
                height: working.linear.height,
                bgra,
                elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
                source_kind: "raw-fallback",
            });
        }

        if is_jxl_path(path) {
            let img = decode_jxl_dynamic(path)?;
            let resized = resize_dynamic_max_edge(&img, max_edge);
            let (w, h, bgra) = dynamic_to_bgra8(&resized);
            return Ok(DecodedThumbnail {
                width: w,
                height: h,
                bgra,
                elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
                source_kind: "jxl-oxide",
            });
        }

        #[cfg(target_os = "macos")]
        if is_macos_imageio_only_path(path)
            && let Some((lin, is_hdr)) = macos_imageio::decode_imageio_hdr_linear(path, max_edge)
        {
            let mut settings = crate::edits::EditSettings::default();
            if is_hdr {
                settings.hdr_enabled = true;
            }
            let bgra = lin.render_bgra8(&settings);
            return Ok(DecodedThumbnail {
                width: lin.width,
                height: lin.height,
                bgra,
                elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
                source_kind: if is_hdr { "imageio-hdr" } else { "imageio" },
            });
        }

        let img = open_oriented_raster(path)?;
        let resized = resize_dynamic_max_edge(&img, max_edge);
        let (w, h, bgra) = dynamic_to_bgra8(&resized);
        Ok(DecodedThumbnail {
            width: w,
            height: h,
            bgra,
            elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
            source_kind: "standard",
        })
    }

    fn load_fast_preview(&self, path: &Path, max_edge: u32) -> Result<DecodedWorking> {
        let start = Instant::now();
        if !is_raw_path(path) {
            return self.load_linear_working(path, max_edge);
        }

        if crate::metadata::cr3::is_cr3_path(path)
            && let Some(working) = load_cr3_working_fallback(path, max_edge, false, start)
        {
            return Ok(working);
        }

        let embedded = extract_raw_embedded_prefix(path, true, max_edge)
            .ok_or_else(|| anyhow!("no embedded preview"))?;
        let orig_w = embedded.image.width();
        let orig_h = embedded.image.height();
        let resized = resize_dynamic_max_edge(&embedded.image, max_edge);
        let rgb = resized.to_rgb8();
        let linear = LinearImage::from_srgb_rgb8(rgb.width(), rgb.height(), rgb.as_raw());
        let meta = meta_from_raw_metadata(path, embedded.metadata.as_ref(), orig_w, orig_h);
        let total_ms = start.elapsed().as_secs_f32() * 1000.0;

        Ok(DecodedWorking {
            linear,
            meta,
            unpack_ms: total_ms,
            develop_ms: 0.0,
            downscale_ms: 0.0,
            total_ms,
            backend: if embedded.kind.starts_with("prefix-") {
                "embedded JPEG preview (prefix read)"
            } else {
                "embedded JPEG preview"
            },
        })
    }

    fn load_linear_working(&self, path: &Path, max_edge: u32) -> Result<DecodedWorking> {
        let total_start = Instant::now();
        if is_raw_path(path) {
            let t0 = Instant::now();
            let rawler_attempt = (|| -> Result<DecodedWorking> {
                let rawsource =
                    RawSource::new(path).map_err(|e| anyhow!("open raw {}: {e}", path.display()))?;
                let decoder = rawler::get_decoder(&rawsource)
                    .map_err(|e| anyhow!("get decoder {}: {e}", path.display()))?;
                let params = RawDecodeParams::default();
                let rawimage = decoder
                    .raw_image(&rawsource, &params, false)
                    .map_err(|e| anyhow!("decode raw {}: {e}", path.display()))?;
                let md = decoder.raw_metadata(&rawsource, &params).ok();
                let orientation = raw_pixel_orientation(rawimage.orientation, md.as_ref());
                let unpack_ms = t0.elapsed().as_secs_f32() * 1000.0;

                let t1 = Instant::now();
                let develop = Self::linear_develop_pipeline();
                let intermediate = develop
                    .develop_intermediate(&rawimage)
                    .map_err(|e| anyhow!("develop raw {}: {e}", path.display()))?;
                let full_linear = intermediate_to_linear(intermediate);
                let swaps_axes = matches!(
                    orientation,
                    Orientation::Rotate90
                        | Orientation::Rotate270
                        | Orientation::Transpose
                        | Orientation::Transverse
                );
                let (orig_w, orig_h) = if swaps_axes {
                    (full_linear.height, full_linear.width)
                } else {
                    (full_linear.width, full_linear.height)
                };
                let develop_ms = t1.elapsed().as_secs_f32() * 1000.0;

                // Downscale before orientation: box-averaging commutes with 90°/180°/270°/flip
                // and avoids allocating/rotating a full 45 MP (~540 MB) linear buffer.
                let t2 = Instant::now();
                let small_linear = full_linear.downscale_max_edge(max_edge);
                let proxy = apply_orientation_linear(small_linear, orientation);
                let downscale_ms = t2.elapsed().as_secs_f32() * 1000.0;
                let total_ms = total_start.elapsed().as_secs_f32() * 1000.0;

                let meta = meta_from_raw_metadata(path, md.as_ref(), orig_w, orig_h);

                Ok(DecodedWorking {
                    linear: proxy,
                    meta,
                    unpack_ms,
                    develop_ms,
                    downscale_ms,
                    total_ms,
                    backend: "rawler (pure Rust)",
                })
            })();

            match rawler_attempt {
                Ok(working) => return Ok(working),
                Err(err) => {
                    // Adobe DNG Converter fallback for newly released cameras not yet supported by rawler
                    let is_already_dng = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("dng"));
                    if !is_already_dng {
                        let dng_cfg = crate::dng_converter::load_dng_converter_settings();
                        if crate::dng_converter::is_dng_converter_available(&dng_cfg)
                            && let Ok(cached_dng) =
                                crate::dng_converter::convert_raw_to_cached_dng(&dng_cfg, path)
                            && let Ok(mut working) = self.load_linear_working(&cached_dng, max_edge)
                        {
                            working.backend = "Adobe DNG Converter -> rawler";
                            return Ok(working);
                        }
                    }
                    if crate::metadata::cr3::is_cr3_path(path)
                        && let Some(fallback) =
                            load_cr3_working_fallback(path, max_edge, true, total_start)
                    {
                        return Ok(fallback);
                    }
                    return Err(err);
                }
            }
        }

        if is_jxl_path(path) {
            let t0 = Instant::now();
            let (full_linear, is_hdr) = decode_jxl_linear(path)?;
            let orig_w = full_linear.width;
            let orig_h = full_linear.height;
            let unpack_ms = t0.elapsed().as_secs_f32() * 1000.0;
            let t1 = Instant::now();
            let linear = full_linear.downscale_max_edge(max_edge);
            let downscale_ms = t1.elapsed().as_secs_f32() * 1000.0;
            let total_ms = total_start.elapsed().as_secs_f32() * 1000.0;
            return Ok(DecodedWorking {
                linear,
                meta: PhotoMeta {
                    orig_width: orig_w,
                    orig_height: orig_h,
                    is_raw: false,
                    is_hdr,
                    format_label: if is_hdr {
                        "JXL HDR".to_string()
                    } else {
                        "JXL".to_string()
                    },
                    ..Default::default()
                },
                unpack_ms,
                develop_ms: 0.0,
                downscale_ms,
                total_ms,
                backend: "jxl-oxide float32 linear (pure Rust)",
            });
        }

        let t0 = Instant::now();
        #[cfg(target_os = "macos")]
        if let Some((linear, is_hdr)) = macos_imageio::decode_imageio_hdr_linear(path, max_edge) {
            let total_ms = t0.elapsed().as_secs_f32() * 1000.0;
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("IMG")
                .to_ascii_uppercase();
            let orig_w = linear.width;
            let orig_h = linear.height;
            return Ok(DecodedWorking {
                linear,
                meta: PhotoMeta {
                    orig_width: orig_w,
                    orig_height: orig_h,
                    is_raw: false,
                    is_hdr,
                    format_label: if is_hdr { format!("{ext} HDR") } else { ext },
                    ..Default::default()
                },
                unpack_ms: total_ms,
                develop_ms: 0.0,
                downscale_ms: 0.0,
                total_ms,
                backend: if is_hdr {
                    "Apple ImageIO float32 HDR"
                } else {
                    "Apple ImageIO linear"
                },
            });
        }

        let img = open_oriented_raster(path)?;
        let orig_w = img.width();
        let orig_h = img.height();
        let unpack_ms = t0.elapsed().as_secs_f32() * 1000.0;

        let t1 = Instant::now();
        let resized = resize_dynamic_max_edge(&img, max_edge);
        let linear = match resized {
            DynamicImage::ImageRgb16(buf) => {
                LinearImage::from_srgb_rgb16(buf.width(), buf.height(), buf.as_raw())
            }
            other => {
                let rgb = other.to_rgb8();
                LinearImage::from_srgb_rgb8(rgb.width(), rgb.height(), rgb.as_raw())
            }
        };
        let develop_ms = t1.elapsed().as_secs_f32() * 1000.0;
        let total_ms = total_start.elapsed().as_secs_f32() * 1000.0;

        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("IMG")
            .to_ascii_uppercase();

        Ok(DecodedWorking {
            linear,
            meta: PhotoMeta {
                orig_width: orig_w,
                orig_height: orig_h,
                is_raw: false,
                format_label: ext,
                ..Default::default()
            },
            unpack_ms,
            develop_ms,
            downscale_ms: 0.0,
            total_ms,
            backend: "image crate (pure Rust)",
        })
    }

    fn load_linear_full(&self, path: &Path) -> Result<LinearImage> {
        if is_raw_path(path) {
            let rawler_attempt = (|| -> Result<LinearImage> {
                let rawsource =
                    RawSource::new(path).map_err(|e| anyhow!("open raw {}: {e}", path.display()))?;
                let decoder = rawler::get_decoder(&rawsource)
                    .map_err(|e| anyhow!("get decoder {}: {e}", path.display()))?;
                let params = RawDecodeParams::default();
                let rawimage = decoder
                    .raw_image(&rawsource, &params, false)
                    .map_err(|e| anyhow!("decode raw {}: {e}", path.display()))?;
                let develop = Self::linear_develop_pipeline();
                let intermediate = develop
                    .develop_intermediate(&rawimage)
                    .map_err(|e| anyhow!("develop raw {}: {e}", path.display()))?;
                let full_linear = intermediate_to_linear(intermediate);
                let md = decoder.raw_metadata(&rawsource, &params).ok();
                let orientation = raw_pixel_orientation(rawimage.orientation, md.as_ref());
                Ok(apply_orientation_linear(full_linear, orientation))
            })();

            match rawler_attempt {
                Ok(lin) => return Ok(lin),
                Err(err) => {
                    let is_already_dng = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("dng"));
                    if !is_already_dng {
                        let dng_cfg = crate::dng_converter::load_dng_converter_settings();
                        if crate::dng_converter::is_dng_converter_available(&dng_cfg)
                            && let Ok(cached_dng) =
                                crate::dng_converter::convert_raw_to_cached_dng(&dng_cfg, path)
                            && let Ok(lin) = self.load_linear_full(&cached_dng)
                        {
                            return Ok(lin);
                        }
                    }
                    if crate::metadata::cr3::is_cr3_path(path)
                        && let Some((oriented, _)) = decode_cr3_embedded(path, true)
                    {
                        let rgb = oriented.to_rgb8();
                        return Ok(LinearImage::from_srgb_rgb8(
                            rgb.width(),
                            rgb.height(),
                            rgb.as_raw(),
                        ));
                    }
                    return Err(err);
                }
            }
        }

        if is_jxl_path(path) {
            let (linear, _) = decode_jxl_linear(path)?;
            return Ok(linear);
        }

        #[cfg(target_os = "macos")]
        if let Some((linear, _)) = macos_imageio::decode_imageio_hdr_linear(path, 0) {
            // `CGImageSourceCreateImageAtIndex` (max_edge == 0) does not apply EXIF orientation,
            // so apply it explicitly to avoid sideways/upside-down portrait exports.
            let orient_u16 = crate::metadata::read_metadata(path).technical.orientation;
            return Ok(apply_orientation_linear(linear, Orientation::from_u16(orient_u16)));
        }

        let img = open_oriented_raster(path)?;
        match img {
            DynamicImage::ImageRgb16(buf) => Ok(LinearImage::from_srgb_rgb16(
                buf.width(),
                buf.height(),
                buf.as_raw(),
            )),
            other => {
                let rgb = other.to_rgb8();
                Ok(LinearImage::from_srgb_rgb8(
                    rgb.width(),
                    rgb.height(),
                    rgb.as_raw(),
                ))
            }
        }
    }
}

/// Open a raster image (`JPG`, `TIFF`, `PNG`, `WebP`, `BMP`) and automatically apply its EXIF
/// orientation tag (`1..=8`) so portrait photos never load or export sideways/upside-down.
fn open_oriented_raster(path: &Path) -> Result<DynamicImage> {
    let img = image::open(path).with_context(|| format!("open {}", path.display()))?;
    let orientation = read_raster_exif_orientation(path);
    Ok(apply_orientation_dynamic(img, orientation))
}

fn read_raster_exif_orientation(path: &Path) -> Orientation {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let orient_u16 = match ext.as_str() {
        "jpg" | "jpeg" => crate::metadata::jpeg::extract_jpeg_exif_app1(path)
            .and_then(|app1| crate::metadata::exif::parse_exif_app1(&app1))
            .map(|t| t.orientation)
            .unwrap_or(1),
        "tif" | "tiff" => std::fs::read(path)
            .ok()
            .and_then(|b| crate::metadata::exif::parse_tiff_exif(&b))
            .map(|t| t.orientation)
            .unwrap_or(1),
        _ => 1,
    };
    Orientation::from_u16(orient_u16)
}

fn decode_cr3_embedded(path: &Path, want_full: bool) -> Option<(DynamicImage, &'static str)> {
    let (jpeg_bytes, orient_u16, kind) = crate::metadata::cr3::extract_cr3_jpeg(path, want_full)?;
    let img = image::load_from_memory(&jpeg_bytes).ok()?;
    let oriented = apply_orientation_dynamic(img, Orientation::from_u16(orient_u16));
    Some((oriented, kind))
}

fn load_cr3_working_fallback(
    path: &Path,
    max_edge: u32,
    want_full: bool,
    start: Instant,
) -> Option<DecodedWorking> {
    let (oriented, kind) = decode_cr3_embedded(path, want_full)?;
    let orig_w = oriented.width();
    let orig_h = oriented.height();
    let resized = resize_dynamic_max_edge(&oriented, max_edge);
    let rgb = resized.to_rgb8();
    let linear = LinearImage::from_srgb_rgb8(rgb.width(), rgb.height(), rgb.as_raw());
    let tech = crate::metadata::cr3::read_cr3_metadata(path)
        .map(|b| b.technical)
        .unwrap_or_default();
    let meta = PhotoMeta {
        camera: tech.camera,
        lens: tech.lens,
        iso: tech.iso,
        shutter: tech.shutter,
        aperture: tech.aperture,
        focal_length: tech.focal_length,
        orig_width: orig_w,
        orig_height: orig_h,
        is_raw: true,
        is_hdr: false,
        format_label: "CR3".to_string(),
    };
    let total_ms = start.elapsed().as_secs_f32() * 1000.0;
    Some(DecodedWorking {
        linear,
        meta,
        unpack_ms: total_ms,
        develop_ms: 0.0,
        downscale_ms: 0.0,
        total_ms,
        backend: kind,
    })
}

fn is_jxl_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("jxl"))
        .unwrap_or(false)
}

/// Decode a JPEG XL file into an unbounded float32 `LinearImage` where `1.0` equals SDR diffuse
/// white (203 nits), preserving full PQ / HLG / extended-float HDR headroom above `1.0`.
fn decode_jxl_linear(path: &Path) -> Result<(LinearImage, bool)> {
    let mut image = JxlImage::builder()
        .open(path)
        .map_err(|e| anyhow!("open jxl {}: {e}", path.display()))?;
    let meta = &image.image_header().metadata;
    let intensity_target = meta.tone_mapping.intensity_target;
    let is_hdr = matches!(
        &meta.colour_encoding,
        jxl_oxide::color::ColourEncoding::Enum(e) if e.is_hdr()
    ) || intensity_target > 260.0;

    // Request linear sRGB so jxl-oxide performs PQ/HLG/gamut conversion in float32.
    image.request_color_encoding(EnumColourEncoding::srgb_linear(RenderingIntent::Relative));
    let render = image
        .render_frame(0)
        .map_err(|e| anyhow!("render jxl {}: {e}", path.display()))?;
    let fb = render.image_all_channels();
    let w = fb.width() as u32;
    let h = fb.height() as u32;
    let ch = fb.channels();
    let buf = fb.buf();

    // Normalize HDR intensity_target to SDR diffuse white (203 nits = 1.0 linear).
    let nits_scale = if is_hdr && intensity_target > 260.0 {
        intensity_target / 203.0
    } else {
        1.0
    };

    let pixel_count = (w as usize) * (h as usize);
    let mut flat = Vec::with_capacity(pixel_count * 3);
    let mut observed_hdr = is_hdr;
    for i in 0..pixel_count {
        let base = i * ch;
        let r = (buf.get(base).copied().unwrap_or(0.0) * nits_scale).max(0.0);
        let (g, b) = if ch >= 3 {
            (
                (buf.get(base + 1).copied().unwrap_or(r) * nits_scale).max(0.0),
                (buf.get(base + 2).copied().unwrap_or(r) * nits_scale).max(0.0),
            )
        } else {
            // 1-channel Grayscale or 2-channel Grayscale+Alpha
            (r, r)
        };
        // Display P3 SDR red reaches ~1.225 in extended linear sRGB; require > 1.28 to flag HDR
        if r > 1.28 || g > 1.28 || b > 1.28 {
            observed_hdr = true;
        }
        flat.push(r);
        flat.push(g);
        flat.push(b);
    }

    Ok((LinearImage::new(w, h, flat), observed_hdr))
}

fn decode_jxl_dynamic(path: &Path) -> Result<DynamicImage> {
    let (linear, is_hdr) = decode_jxl_linear(path)?;
    let mut settings = crate::edits::EditSettings::default();
    if is_hdr {
        settings.hdr_enabled = true;
    }
    let rgb = linear.render_rgb8(&settings);
    let img =
        RgbImage::from_raw(linear.width, linear.height, rgb).ok_or_else(|| anyhow!("build jxl rgb image"))?;
    Ok(DynamicImage::ImageRgb8(img))
}

pub fn is_raw_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    supported_extensions()
        .iter()
        .any(|&s| ext.eq_ignore_ascii_case(s))
}

/// Returns true for view-only formats (PSD / PSB) that can be browsed & previewed but are
/// strictly excluded from Develop editing, metadata writes, and same-stem XMP edit inheritance.
pub fn is_view_only_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("psd") || ext.eq_ignore_ascii_case("psb"))
        .unwrap_or(false)
}

pub fn is_supported_photo(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    if ext.eq_ignore_ascii_case("jpg")
        || ext.eq_ignore_ascii_case("jpeg")
        || ext.eq_ignore_ascii_case("png")
        || ext.eq_ignore_ascii_case("webp")
        || ext.eq_ignore_ascii_case("tif")
        || ext.eq_ignore_ascii_case("tiff")
        || ext.eq_ignore_ascii_case("bmp")
        || ext.eq_ignore_ascii_case("jxl")
        || ext.eq_ignore_ascii_case("psd")
        || ext.eq_ignore_ascii_case("psb")
    {
        return true;
    }
    #[cfg(target_os = "macos")]
    if ext.eq_ignore_ascii_case("heic")
        || ext.eq_ignore_ascii_case("heif")
        || ext.eq_ignore_ascii_case("hif")
        || ext.eq_ignore_ascii_case("avif")
    {
        return true;
    }
    supported_extensions()
        .iter()
        .any(|&s| ext.eq_ignore_ascii_case(s))
}

/// Pure-Rust read-only flattened composite decoder for Photoshop PSD (v1) and PSB (v2) files.
/// Supports Raw (compression=0) and PackBits RLE (compression=1) in 8-bit/16-bit Grayscale/RGB/CMYK.
pub fn decode_psd_composite(path: &Path) -> Result<DynamicImage> {
    let data = std::fs::read(path).map_err(|e| anyhow!("read PSD {}: {e}", path.display()))?;
    decode_psd_composite_bytes(&data)
}

pub fn decode_psd_composite_bytes(data: &[u8]) -> Result<DynamicImage> {
    if data.len() < 26 || &data[0..4] != b"8BPS" {
        return Err(anyhow!("Invalid PSD/PSB header"));
    }
    let version = u16::from_be_bytes([data[4], data[5]]);
    if version != 1 && version != 2 {
        return Err(anyhow!("Unsupported PSD/PSB version: {version}"));
    }
    let channels = u16::from_be_bytes([data[12], data[13]]) as usize;
    let height = u32::from_be_bytes([data[14], data[15], data[16], data[17]]) as usize;
    let width = u32::from_be_bytes([data[18], data[19], data[20], data[21]]) as usize;
    let depth = u16::from_be_bytes([data[22], data[23]]);
    let color_mode = u16::from_be_bytes([data[24], data[25]]);

    if width == 0 || height == 0 || width > 30_000 || height > 30_000 || channels == 0 || channels > 56 {
        return Err(anyhow!("Unsupported PSD dimensions {width}x{height} ch={channels}"));
    }
    if depth != 8 && depth != 16 {
        return Err(anyhow!("Unsupported PSD bit depth: {depth}"));
    }

    let mut pos = 26usize;
    let read_u32 = |buf: &[u8], p: &mut usize| -> Result<usize> {
        let end = p
            .checked_add(4)
            .filter(|&e| e <= buf.len())
            .ok_or_else(|| anyhow!("Truncated PSD section length"))?;
        let v = u32::from_be_bytes([buf[*p], buf[*p + 1], buf[*p + 2], buf[*p + 3]]) as usize;
        *p = end;
        Ok(v)
    };
    let read_u64 = |buf: &[u8], p: &mut usize| -> Result<usize> {
        let end = p
            .checked_add(8)
            .filter(|&e| e <= buf.len())
            .ok_or_else(|| anyhow!("Truncated PSB section length"))?;
        let raw = u64::from_be_bytes([
            buf[*p],
            buf[*p + 1],
            buf[*p + 2],
            buf[*p + 3],
            buf[*p + 4],
            buf[*p + 5],
            buf[*p + 6],
            buf[*p + 7],
        ]);
        let v = usize::try_from(raw).map_err(|_| anyhow!("PSB section length overflow"))?;
        *p = end;
        Ok(v)
    };

    // 1. Color Mode Data
    let color_len = read_u32(data, &mut pos)?;
    pos = pos
        .checked_add(color_len)
        .filter(|&p| p <= data.len())
        .ok_or_else(|| anyhow!("PSD color mode overflow"))?;
    // 2. Image Resources
    let res_len = read_u32(data, &mut pos)?;
    pos = pos
        .checked_add(res_len)
        .filter(|&p| p <= data.len())
        .ok_or_else(|| anyhow!("PSD resource overflow"))?;
    // 3. Layer and Mask Information (u32 for PSD, u64 for PSB)
    let layer_len = if version == 2 {
        read_u64(data, &mut pos)?
    } else {
        read_u32(data, &mut pos)?
    };
    pos = pos
        .checked_add(layer_len)
        .filter(|&p| p <= data.len())
        .ok_or_else(|| anyhow!("PSD layer section overflow"))?;

    if pos.checked_add(2).is_none_or(|e| e > data.len()) {
        return Err(anyhow!("Missing PSD Image Data section"));
    }
    let compression = u16::from_be_bytes([data[pos], data[pos + 1]]);
    pos += 2;

    let bytes_per_sample = (depth / 8) as usize;
    let row_bytes = width
        .checked_mul(bytes_per_sample)
        .ok_or_else(|| anyhow!("PSD row size overflow"))?;
    let plane_bytes = row_bytes
        .checked_mul(height)
        .ok_or_else(|| anyhow!("PSD plane size overflow"))?;
    let needed_channels = match color_mode {
        1 => 1usize,        // Grayscale
        3 => 3usize,        // RGB
        4 => 4usize,        // CMYK
        _ => channels.min(3),
    };
    if channels < needed_channels {
        return Err(anyhow!("PSD has {channels} channels, expected >= {needed_channels}"));
    }

    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(needed_channels);
    match compression {
        0 => {
            // Raw planar channel data
            for _ in 0..needed_channels {
                let end = pos
                    .checked_add(plane_bytes)
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| anyhow!("Truncated raw PSD image data"))?;
                planes.push(data[pos..end].to_vec());
                pos = end;
            }
        }
        1 => {
            // PackBits RLE: row byte-count table first (u16 per scanline in PSD, u32 in PSB)
            let total_rows = channels
                .checked_mul(height)
                .ok_or_else(|| anyhow!("PSD row count overflow"))?;
            let count_size = if version == 2 { 4usize } else { 2usize };
            let table_bytes = total_rows
                .checked_mul(count_size)
                .ok_or_else(|| anyhow!("PSD RLE table overflow"))?;
            if pos.checked_add(table_bytes).is_none_or(|e| e > data.len()) {
                return Err(anyhow!("Truncated PSD RLE row count table"));
            }
            let mut row_counts = Vec::with_capacity(total_rows);
            for _ in 0..total_rows {
                let c = if version == 2 {
                    read_u32(data, &mut pos)?
                } else {
                    let v = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
                    pos += 2;
                    v
                };
                row_counts.push(c);
            }
            for ch in 0..needed_channels {
                let mut plane = Vec::with_capacity(plane_bytes);
                for y in 0..height {
                    let packed_len = row_counts[ch * height + y];
                    if pos + packed_len > data.len() {
                        return Err(anyhow!("Truncated PSD RLE scanline"));
                    }
                    decode_packbits_row(&data[pos..pos + packed_len], row_bytes, &mut plane);
                    pos += packed_len;
                }
                planes.push(plane);
            }
        }
        other => {
            return Err(anyhow!("Unsupported PSD compression method: {other}"));
        }
    }

    let sample8 = |ch: usize, px_idx: usize| -> u8 {
        if bytes_per_sample == 1 {
            planes[ch][px_idx]
        } else {
            planes[ch][px_idx * 2] // MSB of big-endian 16-bit sample
        }
    };

    let mut rgb = vec![0u8; width * height * 3];
    for i in 0..(width * height) {
        let o = i * 3;
        match color_mode {
            1 => {
                let v = sample8(0, i);
                rgb[o] = v;
                rgb[o + 1] = v;
                rgb[o + 2] = v;
            }
            4 if needed_channels >= 4 => {
                // PSD CMYK stores inverted ink values (255 = 0% ink, 0 = 100% ink)
                let c = sample8(0, i) as f32 / 255.0;
                let m = sample8(1, i) as f32 / 255.0;
                let y = sample8(2, i) as f32 / 255.0;
                let k = sample8(3, i) as f32 / 255.0;
                rgb[o] = (c * k * 255.0).round().clamp(0.0, 255.0) as u8;
                rgb[o + 1] = (m * k * 255.0).round().clamp(0.0, 255.0) as u8;
                rgb[o + 2] = (y * k * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            _ => {
                rgb[o] = sample8(0, i);
                rgb[o + 1] = sample8(1.min(needed_channels - 1), i);
                rgb[o + 2] = sample8(2.min(needed_channels - 1), i);
            }
        }
    }

    let img = RgbImage::from_raw(width as u32, height as u32, rgb)
        .ok_or_else(|| anyhow!("build PSD RGB image"))?;
    Ok(DynamicImage::ImageRgb8(img))
}

fn decode_packbits_row(src: &[u8], expected_len: usize, out: &mut Vec<u8>) {
    let start_len = out.len();
    let mut i = 0usize;
    while i < src.len() && out.len() - start_len < expected_len {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let count = (n as usize) + 1;
            let end = (i + count).min(src.len());
            out.extend_from_slice(&src[i..end]);
            i = end;
        } else if n != -128 {
            let count = (1 - (n as i32)) as usize;
            if i < src.len() {
                let val = src[i];
                i += 1;
                let take = count.min(expected_len - (out.len() - start_len));
                out.resize(out.len() + take, val);
            }
        }
    }
    while out.len() - start_len < expected_len {
        out.push(0);
    }
    out.truncate(start_len + expected_len);
}

#[cfg(target_os = "macos")]
fn is_macos_imageio_only_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "heic" | "heif" | "hif" | "avif"
            )
        })
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
mod macos_imageio {
    use crate::edits::LinearImage;
    use std::ffi::{CStr, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    const RTLD_DEFAULT: *mut c_void = (-2isize) as *mut c_void;

    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *mut c_void);
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *mut c_void,
            buffer: *const u8,
            buf_len: isize,
            is_directory: u8,
        ) -> *mut c_void;
        fn CFDictionaryCreate(
            allocator: *mut c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *mut c_void;
        fn CFNumberCreate(
            allocator: *mut c_void,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> *mut c_void;
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageSourceCreateWithURL(url: *mut c_void, options: *mut c_void) -> *mut c_void;
        fn CGImageSourceCreateImageAtIndex(
            isrc: *mut c_void,
            index: usize,
            options: *mut c_void,
        ) -> *mut c_void;
        fn CGImageSourceCreateThumbnailAtIndex(
            isrc: *mut c_void,
            index: usize,
            options: *mut c_void,
        ) -> *mut c_void;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGImageGetWidth(image: *mut c_void) -> usize;
        fn CGImageGetHeight(image: *mut c_void) -> usize;
        fn CGImageRelease(image: *mut c_void);
        fn CGColorSpaceCreateWithName(name: *mut c_void) -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGContextDrawImage(c: *mut c_void, rect: CGRect, image: *mut c_void);
        fn CGContextRelease(c: *mut c_void);
    }

    unsafe fn lookup_cf_const(name: &CStr) -> *mut c_void {
        let sym = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
        if sym.is_null() {
            return ptr::null_mut();
        }
        unsafe { *(sym as *const *mut c_void) }
    }

    unsafe fn lookup_sym_addr(name: &CStr) -> *const c_void {
        unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) as *const c_void }
    }

    /// Decode an image via macOS ImageIO requesting HDR (`kCGImageSourceDecodeToHDR` on macOS 14+)
    /// and drawing into a 32-bit float `kCGColorSpaceExtendedLinearSRGB` bitmap context.
    /// Supports Apple/ISO Gain-Map JPEGs, Canon/Sony/iPhone HEIC/HIF PQ/HLG, AVIF, HDR PNG, and TIFF.
    /// `max_edge == 0` decodes full native resolution; `max_edge > 0` decodes oriented thumbnail up to `max_edge`.
    pub fn decode_imageio_hdr_linear(path: &Path, max_edge: u32) -> Option<(LinearImage, bool)> {
        let bytes = path.as_os_str().as_bytes();
        if bytes.is_empty() {
            return None;
        }
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(
                ptr::null_mut(),
                bytes.as_ptr(),
                bytes.len() as isize,
                0,
            );
            if url.is_null() {
                return None;
            }
            let src = CGImageSourceCreateWithURL(url, ptr::null_mut());
            CFRelease(url);
            if src.is_null() {
                return None;
            }

            let key_cbs = lookup_sym_addr(c"kCFTypeDictionaryKeyCallBacks");
            let val_cbs = lookup_sym_addr(c"kCFTypeDictionaryValueCallBacks");
            let cf_true = lookup_cf_const(c"kCFBooleanTrue");
            let k_decode_req = lookup_cf_const(c"kCGImageSourceDecodeRequest");
            let v_decode_hdr = lookup_cf_const(c"kCGImageSourceDecodeToHDR");
            let k_thumb_always = lookup_cf_const(c"kCGImageSourceCreateThumbnailFromImageAlways");
            let k_thumb_xform = lookup_cf_const(c"kCGImageSourceCreateThumbnailWithTransform");
            let k_thumb_max = lookup_cf_const(c"kCGImageSourceThumbnailMaxPixelSize");
            let k_cache_imm = lookup_cf_const(c"kCGImageSourceShouldCacheImmediately");

            let mut keys: Vec<*const c_void> = Vec::with_capacity(5);
            let mut vals: Vec<*const c_void> = Vec::with_capacity(5);
            let mut owned_num: *mut c_void = ptr::null_mut();

            if !k_decode_req.is_null() && !v_decode_hdr.is_null() {
                keys.push(k_decode_req);
                vals.push(v_decode_hdr);
            }
            if !k_cache_imm.is_null() && !cf_true.is_null() {
                keys.push(k_cache_imm);
                vals.push(cf_true);
            }

            let cg_img = if max_edge > 0 && !k_thumb_max.is_null() && !cf_true.is_null() {
                if !k_thumb_always.is_null() {
                    keys.push(k_thumb_always);
                    vals.push(cf_true);
                }
                if !k_thumb_xform.is_null() {
                    keys.push(k_thumb_xform);
                    vals.push(cf_true);
                }
                let max_i32 = max_edge as i32;
                // kCFNumberSInt32Type = 3
                owned_num = CFNumberCreate(ptr::null_mut(), 3, &max_i32 as *const i32 as *const c_void);
                if !owned_num.is_null() {
                    keys.push(k_thumb_max);
                    vals.push(owned_num);
                }
                let opts = CFDictionaryCreate(
                    ptr::null_mut(),
                    keys.as_ptr(),
                    vals.as_ptr(),
                    keys.len() as isize,
                    key_cbs,
                    val_cbs,
                );
                let img = CGImageSourceCreateThumbnailAtIndex(src, 0, opts);
                if !opts.is_null() {
                    CFRelease(opts);
                }
                img
            } else {
                let opts = CFDictionaryCreate(
                    ptr::null_mut(),
                    keys.as_ptr(),
                    vals.as_ptr(),
                    keys.len() as isize,
                    key_cbs,
                    val_cbs,
                );
                let img = CGImageSourceCreateImageAtIndex(src, 0, opts);
                if !opts.is_null() {
                    CFRelease(opts);
                }
                img
            };

            if !owned_num.is_null() {
                CFRelease(owned_num);
            }
            CFRelease(src);
            if cg_img.is_null() {
                return None;
            }

            let w = CGImageGetWidth(cg_img);
            let h = CGImageGetHeight(cg_img);
            if w == 0 || h == 0 || w > 16384 || h > 16384 {
                CGImageRelease(cg_img);
                return None;
            }

            let cs_name = lookup_cf_const(c"kCGColorSpaceExtendedLinearSRGB");
            if cs_name.is_null() {
                CGImageRelease(cg_img);
                return None;
            }
            let cs = CGColorSpaceCreateWithName(cs_name);
            if cs.is_null() {
                CGImageRelease(cg_img);
                return None;
            }

            let mut rgba_f32 = vec![0.0f32; w * h * 4];
            // kCGImageAlphaPremultipliedLast (1) | kCGBitmapFloatComponents (1 << 8) | kCGBitmapByteOrder32Host (2 << 12)
            let bitmap_info: u32 = 1 | (1 << 8) | (2 << 12);
            let ctx = CGBitmapContextCreate(
                rgba_f32.as_mut_ptr() as *mut c_void,
                w,
                h,
                32,
                w * 16,
                cs,
                bitmap_info,
            );
            CGColorSpaceRelease(cs);
            if ctx.is_null() {
                CGImageRelease(cg_img);
                return None;
            }

            CGContextDrawImage(
                ctx,
                CGRect {
                    origin: CGPoint { x: 0.0, y: 0.0 },
                    size: CGSize {
                        width: w as f64,
                        height: h as f64,
                    },
                },
                cg_img,
            );
            CGContextRelease(ctx);
            CGImageRelease(cg_img);

            let mut flat = Vec::with_capacity(w * h * 3);
            let mut peak = 0.0f32;
            for px in rgba_f32.chunks_exact(4) {
                let a = px[3];
                let (r, g, b) = if a > 1e-4 && a < 0.999 {
                    (px[0] / a, px[1] / a, px[2] / a)
                } else {
                    (px[0], px[1], px[2])
                };
                let r = if r.is_finite() { r.max(0.0) } else { 0.0 };
                let g = if g.is_finite() { g.max(0.0) } else { 0.0 };
                let b = if b.is_finite() { b.max(0.0) } else { 0.0 };
                peak = peak.max(r).max(g).max(b);
                flat.push(r);
                flat.push(g);
                flat.push(b);
            }

            // Display P3 SDR red reaches ~1.225 in extended linear sRGB; require > 1.28 to avoid
            // false HDR classification on standard SDR Display P3 JPEGs/HEICs.
            let is_hdr = peak > 1.28;
            Some((LinearImage::new(w as u32, h as u32, flat), is_hdr))
        }
    }
}

pub fn scan_directory(dir: &Path) -> Result<Vec<PhotoEntry>> {
    let mut entries = Vec::new();
    let rd = std::fs::read_dir(dir).with_context(|| format!("read directory {}", dir.display()))?;

    for item in rd.flatten() {
        let path = item.path();
        if path.is_file() && is_supported_photo(&path) {
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unnamed")
                .to_string();
            if file_name.starts_with('.') {
                continue;
            }
            let extension = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            let is_raw = supported_extensions().iter().any(|&s| s == extension);
            let fs_meta = item.metadata().ok();
            let file_size_bytes = fs_meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let date_added_secs = fs_meta
                .as_ref()
                .and_then(|m| m.created().ok().or_else(|| m.modified().ok()))
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            entries.push(PhotoEntry {
                is_raw,
                path,
                file_name,
                extension,
                file_size_bytes,
                date_added_secs,
            });
        }
    }

    entries.sort_by_cached_key(|e| e.file_name.to_lowercase());
    Ok(entries)
}

/// List immediate non-hidden subdirectories for the left sidebar folder tree.
pub fn list_subdirectories(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && !p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.starts_with('.'))
                    .unwrap_or(true)
        })
        .collect();
    dirs.sort_by_cached_key(|p| {
        p.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase()
    });
    dirs
}

/// System location entry displayed in the left sidebar's "Locations" section.
#[derive(Debug, Clone)]
pub struct SystemLocation {
    pub label: String,
    pub path: PathBuf,
    pub is_home: bool,
    pub is_removable: bool,
    pub has_dcim: bool,
}

/// Safely eject/unmount a removable volume or memory card (macOS `diskutil eject`, Linux `udisksctl`/`umount`).
pub fn eject_volume(path: &Path) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("diskutil")
            .arg("eject")
            .arg(path)
            .output()
            .map_err(|e| anyhow!("failed to run diskutil eject: {e}"))?;
        if out.status.success() {
            let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok(if msg.is_empty() {
                format!("Ejected {}", path.display())
            } else {
                msg
            });
        }
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(anyhow!(
            "Eject failed: {}",
            if err.is_empty() {
                format!("exit {}", out.status)
            } else {
                err
            }
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        // Try `umount` (works cleanly on user-mounted FUSE/udisks2 paths without root on modern Linux)
        let out = std::process::Command::new("umount")
            .arg(path)
            .output()
            .map_err(|e| anyhow!("failed to run umount: {e}"))?;
        if out.status.success() {
            return Ok(format!("Ejected {}", path.display()));
        }
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(anyhow!(
            "Eject failed: {}",
            if err.is_empty() {
                format!("exit {}", out.status)
            } else {
                err
            }
        ))
    }
}

/// Discover user Home directory and mounted drives/volumes (including camera SD cards).
pub fn list_system_locations() -> Vec<SystemLocation> {
    let mut locs = Vec::new();
    if let Some(home) = dirs::home_dir() {
        let label = home
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Home")
            .to_string();
        locs.push(SystemLocation {
            label,
            path: home,
            is_home: true,
            is_removable: false,
            has_dcim: false,
        });
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(rd) = std::fs::read_dir("/Volumes") {
            let mut vols: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && !p
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(|n| n.starts_with('.'))
                            .unwrap_or(true)
                })
                .collect();
            vols.sort_by_cached_key(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase()
            });
            for v in vols {
                let label = v
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Volume")
                    .to_string();
                let is_root_vol = v.canonicalize().ok().as_deref() == Some(Path::new("/"));
                let has_dcim = !is_root_vol && v.join("DCIM").is_dir();
                locs.push(SystemLocation {
                    label,
                    path: v,
                    is_home: false,
                    is_removable: !is_root_vol,
                    has_dcim,
                });
            }
        }
        if locs.iter().all(|l| l.is_home) {
            locs.push(SystemLocation {
                label: "Macintosh HD".to_string(),
                path: PathBuf::from("/"),
                is_home: false,
                is_removable: false,
                has_dcim: false,
            });
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        locs.push(SystemLocation {
            label: "Root (/)".to_string(),
            path: PathBuf::from("/"),
            is_home: false,
            is_removable: false,
            has_dcim: false,
        });
        for mount_root in ["/media", "/mnt", "/run/media"] {
            if let Ok(rd) = std::fs::read_dir(mount_root) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    // On Linux desktops (udisks2), removable cards mount at `/run/media/$USER/<LABEL>`
                    // or `/media/$USER/<LABEL>`. Expand the user directory one level when it holds
                    // mounted volumes rather than showing the parent username folder.
                    let p_has_dcim = p.join("DCIM").is_dir();
                    let mut expanded_children = Vec::new();
                    if (mount_root == "/run/media" || mount_root == "/media")
                        && !p_has_dcim
                        && let Ok(sub_rd) = std::fs::read_dir(&p)
                    {
                        for sub in sub_rd.flatten() {
                            let sp = sub.path();
                            if sp.is_dir() {
                                expanded_children.push(sp);
                            }
                        }
                    }
                    if !expanded_children.is_empty() {
                        expanded_children.sort();
                        for sp in expanded_children {
                            let label = sp
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("Drive")
                                .to_string();
                            let has_dcim = sp.join("DCIM").is_dir();
                            locs.push(SystemLocation {
                                label,
                                path: sp,
                                is_home: false,
                                is_removable: true,
                                has_dcim,
                            });
                        }
                    } else {
                        let label = p
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Drive")
                            .to_string();
                        locs.push(SystemLocation {
                            label,
                            path: p,
                            is_home: false,
                            is_removable: true,
                            has_dcim: p_has_dcim,
                        });
                    }
                }
            }
        }
    }

    locs
}

fn intermediate_to_linear(intermediate: Intermediate) -> LinearImage {
    match intermediate {
        Intermediate::ThreeColor(pix) => {
            let w = pix.width as u32;
            let h = pix.height as u32;
            let flat = bytemuck::cast_slice::<[f32; 3], f32>(&pix.data).to_vec();
            LinearImage::new(w, h, flat)
        }
        Intermediate::FourColor(pix) => {
            let w = pix.width as u32;
            let h = pix.height as u32;
            let mut flat = vec![0.0f32; pix.data.len() * 3];
            flat.par_chunks_mut(3)
                .zip(pix.data.par_iter())
                .for_each(|(dst, rgba)| {
                    dst[0] = rgba[0];
                    dst[1] = rgba[1];
                    dst[2] = rgba[2];
                });
            LinearImage::new(w, h, flat)
        }
        Intermediate::Monochrome(pix) => {
            let w = pix.width as u32;
            let h = pix.height as u32;
            let mut flat = vec![0.0f32; pix.data.len() * 3];
            flat.par_chunks_mut(3)
                .zip(pix.data.par_iter())
                .for_each(|(dst, &v)| {
                    dst[0] = v;
                    dst[1] = v;
                    dst[2] = v;
                });
            LinearImage::new(w, h, flat)
        }
    }
}

fn meta_from_raw_metadata(
    path: &Path,
    md: Option<&RawMetadata>,
    orig_width: u32,
    orig_height: u32,
) -> PhotoMeta {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("RAW")
        .to_ascii_uppercase();

    let Some(md) = md else {
        return PhotoMeta {
            orig_width,
            orig_height,
            is_raw: true,
            format_label: ext,
            ..Default::default()
        };
    };

    let camera = match (md.make.trim(), md.model.trim()) {
        ("", "") => None,
        (make, model) if model.to_lowercase().starts_with(&make.to_lowercase()) => {
            Some(model.to_string())
        }
        (make, model) if !make.is_empty() && !model.is_empty() => Some(format!("{make} {model}")),
        (make, "") => Some(make.to_string()),
        ("", model) => Some(model.to_string()),
        _ => None,
    };

    let lens = md
        .lens
        .as_ref()
        .map(|l| l.lens_name.clone())
        .or_else(|| md.exif.lens_model.clone())
        .filter(|s| !s.trim().is_empty());

    let iso = md
        .exif
        .iso_speed_ratings
        .map(|v| v as u32)
        .or(md.exif.iso_speed)
        .or(md.exif.recommended_exposure_index);

    let shutter = md.exif.exposure_time.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        let secs = r.n as f32 / r.d as f32;
        if secs >= 1.0 {
            Some(format!("{secs:.1} s"))
        } else {
            let denom = (1.0 / secs).round() as u32;
            Some(format!("1/{denom} s"))
        }
    });

    let aperture = md.exif.fnumber.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        Some(format!("f/{:.1}", r.n as f32 / r.d as f32))
    });

    let focal_length = md.exif.focal_length.and_then(|r| {
        if r.d == 0 || r.n == 0 {
            return None;
        }
        Some(format!("{:.0} mm", r.n as f32 / r.d as f32))
    });

    PhotoMeta {
        camera,
        lens,
        iso,
        shutter,
        aperture,
        focal_length,
        orig_width,
        orig_height,
        is_raw: true,
        is_hdr: true,
        format_label: ext,
    }
}

/// The orientation to apply to a rawler-decoded RAW. rawler 0.8 reports `Normal` from
/// `raw_image(..).orientation` for many Sony ARW portrait shots whose EXIF orientation (which
/// `raw_metadata(..).exif.orientation` does report) is 8. Crops, masks and the sidecar
/// orientation logic use the EXIF value, as SwiftUI does, so fall back to it here; otherwise
/// those photos decode sideways.
pub(crate) fn raw_pixel_orientation(decoded: Orientation, metadata: Option<&RawMetadata>) -> Orientation {
    if !matches!(decoded, Orientation::Normal | Orientation::Unknown) {
        return decoded;
    }
    match metadata.and_then(|m| m.exif.orientation).map(Orientation::from_u16) {
        Some(exif) if !matches!(exif, Orientation::Unknown) => exif,
        _ => decoded,
    }
}

fn apply_orientation_dynamic(img: DynamicImage, orientation: Orientation) -> DynamicImage {
    match orientation {
        Orientation::Rotate90 => img.rotate90(),
        Orientation::Rotate180 => img.rotate180(),
        Orientation::Rotate270 => img.rotate270(),
        Orientation::HorizontalFlip => img.fliph(),
        Orientation::VerticalFlip => img.flipv(),
        Orientation::Transpose => img.rotate90().fliph(),
        Orientation::Transverse => img.rotate270().fliph(),
        Orientation::Normal | Orientation::Unknown => img,
    }
}

fn apply_orientation_linear(img: LinearImage, orientation: Orientation) -> LinearImage {
    match orientation {
        Orientation::Normal | Orientation::Unknown => img,
        Orientation::Rotate90 => img.rotated_quarter_turns(1),
        Orientation::Rotate180 => img.rotated_quarter_turns(2),
        Orientation::Rotate270 => img.rotated_quarter_turns(3),
        Orientation::HorizontalFlip => img.flipped(true, false),
        Orientation::VerticalFlip => img.flipped(false, true),
        Orientation::Transpose => img.rotated_quarter_turns(1).flipped(true, false),
        Orientation::Transverse => img.rotated_quarter_turns(3).flipped(true, false),
    }
}

fn resize_dynamic_max_edge(img: &DynamicImage, max_edge: u32) -> DynamicImage {
    let longest = img.width().max(img.height());
    if longest <= max_edge {
        return img.clone();
    }
    img.thumbnail(max_edge, max_edge)
}

pub fn dynamic_to_bgra8(img: &DynamicImage) -> (u32, u32, Vec<u8>) {
    match img {
        DynamicImage::ImageRgb8(rgb) => {
            let (w, h) = rgb.dimensions();
            let src = rgb.as_raw();
            let mut dst = vec![255u8; (w as usize) * (h as usize) * 4];
            if dst.len() >= 256 * 1024 {
                dst.par_chunks_mut(4096 * 4)
                    .zip(src.par_chunks(4096 * 3))
                    .for_each(|(d_chunk, s_chunk)| {
                        for (d, s) in d_chunk.chunks_exact_mut(4).zip(s_chunk.chunks_exact(3)) {
                            d[0] = s[2];
                            d[1] = s[1];
                            d[2] = s[0];
                            d[3] = 255;
                        }
                    });
            } else {
                for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(3)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                }
            }
            (w, h, dst)
        }
        DynamicImage::ImageRgba8(rgba) => {
            let (w, h) = rgba.dimensions();
            let src = rgba.as_raw();
            let mut dst = vec![0u8; src.len()];
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
            (w, h, dst)
        }
        _ => {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut bytes = rgba.into_raw();
            for px in bytes.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            (w, h, bytes)
        }
    }
}

pub fn bgra8_to_render_image(width: u32, height: u32, bgra: Vec<u8>) -> Option<gpui::RenderImage> {
    let buf: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, bgra)?;
    let frame = image::Frame::new(buf);
    Some(gpui::RenderImage::new(smallvec::SmallVec::from_elem(
        frame, 1,
    )))
}

/// Generate a set of sample JPEG photos (with embedded IPTC+XMP metadata) so users can immediately
/// test batch metadata, variables, star ratings, color labels, scopes, and RAW/JPG editing.
pub fn ensure_demo_folder() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join("aagedal-photo-agent-demo");
    std::fs::create_dir_all(&dir)?;

    let samples: [(&str, fn(f32, f32) -> [f32; 3]); 6] = [
        ("01_golden_hour_oslo.jpg", scene_golden_hour),
        ("02_studio_color_checker.jpg", scene_color_checker),
        ("03_alpine_alpenglow.jpg", scene_alpine),
        ("04_neon_rain_press.jpg", scene_neon),
        ("05_misty_pine_valley.jpg", scene_misty_valley),
        ("06_nordic_architecture.jpg", scene_architecture),
    ];

    for (idx, (name, generator)) in samples.iter().enumerate() {
        let path = dir.join(name);
        if path.exists() {
            continue;
        }
        let w = 1440u32;
        let h = 960u32;
        let mut pixels = vec![0.0f32; (w as usize) * (h as usize) * 3];
        for y in 0..h {
            let v = y as f32 / (h - 1) as f32;
            for x in 0..w {
                let u = x as f32 / (w - 1) as f32;
                let rgb = generator(u, v);
                let p = ((y * w + x) as usize) * 3;
                pixels[p] = rgb[0];
                pixels[p + 1] = rgb[1];
                pixels[p + 2] = rgb[2];
            }
        }
        let lin = LinearImage::new(w, h, pixels);
        let rgb8 = lin.render_rgb8(&crate::edits::EditSettings::default());
        let img = RgbImage::from_raw(w, h, rgb8).ok_or_else(|| anyhow!("build sample image"))?;
        img.save(&path)?;

        // Seed realistic press IPTC+XMP metadata onto first couple of demo JPEGs
        if idx < 3 {
            let mut meta = crate::metadata::PhotoMetadata {
                headline: format!("Demo Assignment #{}", idx + 1),
                description: format!("2026-06-19 Oslo, Norway: Sample photojournalism frame #{}", idx + 1),
                keywords: vec!["demo".to_string(), "editorial".to_string(), "Norway".to_string()],
                creators: vec!["Truls Aagedal".to_string()],
                copyright: "Truls Aagedal / TV 2".to_string(),
                digital_source_type: crate::metadata::DigitalSourceType::DigitalCapture,
                rating: (5 - idx as u8).clamp(1, 5),
                color_label: match idx {
                    0 => crate::metadata::ColorLabel::Green,
                    1 => crate::metadata::ColorLabel::Purple,
                    _ => crate::metadata::ColorLabel::Blue,
                },
                date_created: Some("2026-06-19T14:30:00".to_string()),
                ..Default::default()
            };
            meta.location_created.city = "Oslo".to_string();
            meta.location_created.country = "Norway".to_string();
            meta.location_created.country_code = "NOR".to_string();
            let _ = crate::metadata::write_metadata(&path, &meta, None);
        }
    }

    Ok(dir)
}

fn scene_golden_hour(u: f32, v: f32) -> [f32; 3] {
    let sun_dx = u - 0.72;
    let sun_dy = (v - 0.34) * 0.66;
    let sun_dist = (sun_dx * sun_dx + sun_dy * sun_dy).sqrt();
    let sun_glow = (-sun_dist * 5.0).exp() * 1.4;

    let ridge1 = 0.54 + 0.08 * (u * 5.2).sin() + 0.03 * (u * 13.0).cos();
    let ridge2 = 0.66 + 0.06 * (u * 3.8 + 1.4).sin() + 0.025 * (u * 19.0).sin();

    if v < ridge1 {
        let sky_t = (v / ridge1).clamp(0.0, 1.0);
        let r = 0.06 + 0.55 * sky_t.powf(1.5) + sun_glow * 1.1;
        let g = 0.11 + 0.30 * sky_t.powf(1.8) + sun_glow * 0.65;
        let b = 0.30 + 0.12 * (1.0 - sky_t) + sun_glow * 0.25;
        [r, g, b]
    } else if v < ridge2 {
        let haze = ((v - ridge1) / (ridge2 - ridge1)).clamp(0.0, 1.0);
        [
            0.09 + 0.05 * (1.0 - haze) + sun_glow * 0.12,
            0.08 + 0.04 * (1.0 - haze) + sun_glow * 0.07,
            0.13 + 0.05 * (1.0 - haze),
        ]
    } else {
        let fg = ((v - ridge2) / (1.0 - ridge2)).clamp(0.0, 1.0);
        let tex = 0.015 * ((u * 90.0).sin() * (v * 60.0).cos());
        [
            (0.03 + 0.03 * fg + tex).max(0.01),
            (0.035 + 0.025 * fg + tex).max(0.01),
            (0.04 + 0.02 * fg).max(0.01),
        ]
    }
}

fn scene_color_checker(u: f32, v: f32) -> [f32; 3] {
    let bg = [0.06, 0.06, 0.065];
    if !(0.08..=0.92).contains(&u) || !(0.10..=0.90).contains(&v) {
        return bg;
    }
    let gx = ((u - 0.08) / 0.84) * 6.0;
    let gy = ((v - 0.10) / 0.80) * 4.0;
    if gx.fract() < 0.07 || gx.fract() > 0.93 || gy.fract() < 0.09 || gy.fract() > 0.91 {
        return [0.025, 0.025, 0.028];
    }
    let idx = (gy.floor() as usize).min(3) * 6 + (gx.floor() as usize).min(5);
    let swatches: [[f32; 3]; 24] = [
        [0.17, 0.08, 0.05],
        [0.52, 0.30, 0.21],
        [0.11, 0.20, 0.34],
        [0.10, 0.16, 0.06],
        [0.22, 0.21, 0.42],
        [0.13, 0.50, 0.42],
        [0.72, 0.20, 0.03],
        [0.08, 0.11, 0.39],
        [0.55, 0.09, 0.12],
        [0.12, 0.05, 0.15],
        [0.36, 0.52, 0.06],
        [0.78, 0.38, 0.03],
        [0.04, 0.06, 0.32],
        [0.07, 0.30, 0.08],
        [0.45, 0.04, 0.04],
        [0.85, 0.62, 0.02],
        [0.48, 0.09, 0.31],
        [0.02, 0.26, 0.39],
        [0.92, 0.92, 0.92],
        [0.58, 0.58, 0.58],
        [0.32, 0.32, 0.32],
        [0.16, 0.16, 0.16],
        [0.07, 0.07, 0.07],
        [0.02, 0.02, 0.02],
    ];
    swatches[idx]
}

fn scene_alpine(u: f32, v: f32) -> [f32; 3] {
    let peak = 0.58
        - 0.30 * (1.0 - ((u - 0.48) * 3.1).abs()).max(0.0)
        - 0.15 * (1.0 - ((u - 0.78) * 4.5).abs()).max(0.0);
    if v < peak {
        let t = v / peak.max(0.01);
        [0.08 + 0.24 * t, 0.14 + 0.22 * t, 0.38 + 0.20 * (1.0 - t)]
    } else if v < 0.72 {
        let sunlit = if u < 0.48 { 1.0 } else { 0.32 };
        let snow = ((0.64 - v) * 8.0).clamp(0.0, 1.0);
        [
            (0.18 + 0.55 * snow) * sunlit,
            (0.16 + 0.38 * snow) * sunlit,
            (0.22 + 0.35 * snow) * (0.45 + 0.55 * sunlit),
        ]
    } else {
        let ripple = 0.015 * ((v * 140.0).sin());
        [
            (0.09 + 0.14 * (1.0 - v) + ripple).max(0.02),
            (0.14 + 0.12 * (1.0 - v) + ripple).max(0.02),
            (0.24 + 0.10 * (1.0 - v)).max(0.03),
        ]
    }
}

fn scene_neon(u: f32, v: f32) -> [f32; 3] {
    let magenta = (-((u - 0.28).powi(2) + (v - 0.38).powi(2)) * 22.0).exp();
    let cyan = (-((u - 0.70).powi(2) + (v - 0.32).powi(2)) * 18.0).exp();
    let amber = (-((u - 0.50).powi(2) + (v - 0.52).powi(2)) * 35.0).exp();
    let wet_road = if v > 0.62 {
        let r_m = (-((u - 0.28).powi(2)) * 45.0).exp() * 0.45;
        let r_c = (-((u - 0.70).powi(2)) * 40.0).exp() * 0.45;
        let ripple = 0.8 + 0.2 * (v * 180.0).sin();
        [r_m * ripple, r_c * 0.8 * ripple, (r_m * 0.6 + r_c) * ripple]
    } else {
        [0.0, 0.0, 0.0]
    };
    [
        0.02 + magenta * 0.9 + amber * 0.8 + wet_road[0],
        0.02 + cyan * 0.85 + amber * 0.45 + wet_road[1],
        0.04 + magenta * 0.5 + cyan * 1.0 + wet_road[2],
    ]
}

fn scene_misty_valley(u: f32, v: f32) -> [f32; 3] {
    let h1 = 0.36 + 0.06 * (u * 4.5).sin();
    let h2 = 0.55 + 0.05 * (u * 6.0 + 2.0).cos();
    let h3 = 0.74 + 0.04 * (u * 8.0 + 1.0).sin();
    let mist = (-((v - 0.58) * 6.0).powi(2)).exp() * 0.28;
    let base = if v < h1 {
        [0.42, 0.48, 0.54]
    } else if v < h2 {
        [0.14, 0.22, 0.19]
    } else if v < h3 {
        [0.07, 0.14, 0.10]
    } else {
        [0.03, 0.07, 0.04]
    };
    [base[0] + mist, base[1] + mist * 1.02, base[2] + mist * 1.05]
}

fn scene_architecture(u: f32, v: f32) -> [f32; 3] {
    let gx = (u * 14.0).fract();
    let gy = (v * 9.0).fract();
    let grid = if gx < 0.08 || gy < 0.08 { 0.04 } else { 0.24 };
    let light = (0.25 + 0.75 * (1.0 - u * 0.6 - v * 0.4)).max(0.08);
    let val = grid * light;
    [val, val * 1.01, val * 1.03]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_psd_composite_reads_uncompressed_rgb_and_flags_view_only() {
        assert!(is_view_only_path(Path::new("/tmp/retouch.psd")));
        assert!(is_view_only_path(Path::new("/tmp/banner.PSB")));
        assert!(is_supported_photo(Path::new("/tmp/retouch.psd")));
        assert!(!is_view_only_path(Path::new("/tmp/photo.cr3")));

        // Build a minimal valid 2x2 8-bit RGB uncompressed PSD (version 1)
        let mut psd = Vec::new();
        psd.extend_from_slice(b"8BPS");
        psd.extend_from_slice(&1u16.to_be_bytes()); // version 1
        psd.extend_from_slice(&[0u8; 6]); // reserved
        psd.extend_from_slice(&3u16.to_be_bytes()); // 3 channels (RGB)
        psd.extend_from_slice(&2u32.to_be_bytes()); // height = 2
        psd.extend_from_slice(&2u32.to_be_bytes()); // width = 2
        psd.extend_from_slice(&8u16.to_be_bytes()); // depth = 8
        psd.extend_from_slice(&3u16.to_be_bytes()); // color mode = RGB
        psd.extend_from_slice(&0u32.to_be_bytes()); // color mode data len
        psd.extend_from_slice(&0u32.to_be_bytes()); // image resources len
        psd.extend_from_slice(&0u32.to_be_bytes()); // layer & mask info len
        psd.extend_from_slice(&0u16.to_be_bytes()); // compression = 0 (Raw)
        psd.extend_from_slice(&[200, 200, 200, 200]); // R plane
        psd.extend_from_slice(&[100, 100, 100, 100]); // G plane
        psd.extend_from_slice(&[50, 50, 50, 50]); // B plane

        let img = decode_psd_composite_bytes(&psd).unwrap().to_rgb8();
        assert_eq!(img.dimensions(), (2, 2));
        assert_eq!(img.get_pixel(0, 0).0, [200, 100, 50]);
    }

    #[test]
    fn progressive_prefix_reader_stops_early_without_reading_full_payload() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "apa-prefix-test-{}-{stamp}.bin",
            std::process::id()
        ));
        // Simulate a 2 MB file where the target signature sits at offset 4096
        let mut payload = vec![0u8; 2 * 1024 * 1024];
        payload[4096..4104].copy_from_slice(b"PREVJPEG");
        std::fs::write(&path, &payload).unwrap();

        let mut observed_sizes = Vec::new();
        let found = read_progressive_prefix(&path, &[1024, 8192, 65536], |slice, is_eof| {
            observed_sizes.push((slice.len(), is_eof));
            slice
                .windows(8)
                .position(|w| w == b"PREVJPEG")
        });

        assert_eq!(found, Some(4096));
        assert_eq!(observed_sizes, vec![(1024, false), (8192, false)]);
        let _ = std::fs::remove_file(&path);
    }
}
