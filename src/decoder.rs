use crate::edits::LinearImage;
use anyhow::{Context, Result, anyhow};
use image::{DynamicImage, ImageBuffer, Rgba};
use rawler::Orientation;
use rawler::decoders::{RawDecodeParams, RawMetadata, supported_extensions};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::rawsource::RawSource;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Metadata summary displayed in Browser and Edit views.
#[derive(Debug, Clone, Default)]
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
    pub format_label: String,
}

impl PhotoMeta {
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
pub struct DecodedThumbnail {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub elapsed_ms: f32,
    pub source_kind: &'static str,
}

/// Decoded working image for interactive non-destructive editing.
#[derive(Debug, Clone)]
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
}

/// Decoder abstraction so `RawlerDecoder` (pure Rust) and future backends
/// (e.g. an optional LibRaw FFI backend) can be swapped or benchmarked cleanly.
pub trait PhotoDecoder: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn load_thumbnail(&self, path: &Path, max_edge: u32) -> Result<DecodedThumbnail>;
    fn load_fast_preview(&self, path: &Path, max_edge: u32) -> Result<DecodedWorking>;
    fn load_linear_working(&self, path: &Path, max_edge: u32) -> Result<DecodedWorking>;
    fn load_linear_full(&self, path: &Path) -> Result<LinearImage>;
}

/// Pure-Rust decoder backed by `rawler` (same RAW crate used by Greycard / DNGLab)
/// and `image` for standard formats.
#[derive(Debug, Default, Clone)]
pub struct RawlerDecoder;

impl RawlerDecoder {
    pub fn new() -> Self {
        Self
    }

    fn linear_develop_pipeline() -> RawDevelop {
        // Scene-referred linear RGB: run full RAW development EXCEPT final sRGB gamma,
        // keeping linear floating-point light for physically accurate exposure/WB/highlights.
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

impl PhotoDecoder for RawlerDecoder {
    fn backend_name(&self) -> &'static str {
        "rawler (pure Rust)"
    }

    fn load_thumbnail(&self, path: &Path, max_edge: u32) -> Result<DecodedThumbnail> {
        let start = Instant::now();
        if is_raw_path(path) {
            let rawsource = RawSource::new(path)
                .map_err(|e| anyhow!("open raw {}: {e}", path.display()))?;
            let decoder = rawler::get_decoder(&rawsource)
                .map_err(|e| anyhow!("get decoder {}: {e}", path.display()))?;
            let params = RawDecodeParams::default();

            let orientation = decoder
                .raw_metadata(&rawsource, &params)
                .ok()
                .and_then(|m| m.exif.orientation)
                .map(Orientation::from_u16)
                .unwrap_or(Orientation::Normal);

            // Fast path: extract embedded JPEG thumbnail/preview (~1-5ms)
            let embedded = decoder
                .thumbnail_image(&rawsource, &params)
                .ok()
                .flatten()
                .map(|img| (img, "embedded-thumb"))
                .or_else(|| {
                    decoder
                        .preview_image(&rawsource, &params)
                        .ok()
                        .flatten()
                        .map(|img| (img, "embedded-preview"))
                })
                .or_else(|| {
                    decoder
                        .full_image(&rawsource, &params)
                        .ok()
                        .flatten()
                        .map(|img| (img, "embedded-full"))
                });

            if let Some((img, kind)) = embedded {
                let oriented = apply_orientation_dynamic(img, orientation);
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

            // Fallback: no embedded JPEG — decode & develop RAW directly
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

        let img = image::open(path).with_context(|| format!("open {}", path.display()))?;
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

        let rawsource =
            RawSource::new(path).map_err(|e| anyhow!("open raw {}: {e}", path.display()))?;
        let decoder = rawler::get_decoder(&rawsource)
            .map_err(|e| anyhow!("get decoder {}: {e}", path.display()))?;
        let params = RawDecodeParams::default();
        let md = decoder.raw_metadata(&rawsource, &params).ok();
        let orientation = md
            .as_ref()
            .and_then(|m| m.exif.orientation)
            .map(Orientation::from_u16)
            .unwrap_or(Orientation::Normal);

        let embedded = decoder
            .preview_image(&rawsource, &params)
            .ok()
            .flatten()
            .or_else(|| decoder.full_image(&rawsource, &params).ok().flatten())
            .or_else(|| decoder.thumbnail_image(&rawsource, &params).ok().flatten())
            .ok_or_else(|| anyhow!("no embedded preview"))?;

        let oriented = apply_orientation_dynamic(embedded, orientation);
        let orig_w = oriented.width();
        let orig_h = oriented.height();
        let resized = resize_dynamic_max_edge(&oriented, max_edge);
        let rgb = resized.to_rgb8();
        let linear = LinearImage::from_srgb_rgb8(rgb.width(), rgb.height(), rgb.as_raw());
        let meta = meta_from_raw_metadata(path, md.as_ref(), orig_w, orig_h);
        let total_ms = start.elapsed().as_secs_f32() * 1000.0;

        Ok(DecodedWorking {
            linear,
            meta,
            unpack_ms: total_ms,
            develop_ms: 0.0,
            downscale_ms: 0.0,
            total_ms,
            backend: "embedded JPEG preview",
        })
    }

    fn load_linear_working(&self, path: &Path, max_edge: u32) -> Result<DecodedWorking> {
        let total_start = Instant::now();
        if is_raw_path(path) {
            let t0 = Instant::now();
            let rawsource =
                RawSource::new(path).map_err(|e| anyhow!("open raw {}: {e}", path.display()))?;
            let decoder = rawler::get_decoder(&rawsource)
                .map_err(|e| anyhow!("get decoder {}: {e}", path.display()))?;
            let params = RawDecodeParams::default();
            let rawimage = decoder
                .raw_image(&rawsource, &params, false)
                .map_err(|e| anyhow!("decode raw {}: {e}", path.display()))?;
            let md = decoder.raw_metadata(&rawsource, &params).ok();
            let unpack_ms = t0.elapsed().as_secs_f32() * 1000.0;

            let t1 = Instant::now();
            let develop = Self::linear_develop_pipeline();
            let intermediate = develop
                .develop_intermediate(&rawimage)
                .map_err(|e| anyhow!("develop raw {}: {e}", path.display()))?;
            let full_linear = intermediate_to_linear(intermediate);
            let oriented = apply_orientation_linear(full_linear, rawimage.orientation);
            let orig_w = oriented.width;
            let orig_h = oriented.height;
            let develop_ms = t1.elapsed().as_secs_f32() * 1000.0;

            let t2 = Instant::now();
            let proxy = oriented.downscale_max_edge(max_edge);
            let downscale_ms = t2.elapsed().as_secs_f32() * 1000.0;
            let total_ms = total_start.elapsed().as_secs_f32() * 1000.0;

            let meta = meta_from_raw_metadata(path, md.as_ref(), orig_w, orig_h);

            return Ok(DecodedWorking {
                linear: proxy,
                meta,
                unpack_ms,
                develop_ms,
                downscale_ms,
                total_ms,
                backend: self.backend_name(),
            });
        }

        let t0 = Instant::now();
        let img = image::open(path).with_context(|| format!("open {}", path.display()))?;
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
            return Ok(apply_orientation_linear(full_linear, rawimage.orientation));
        }

        let img = image::open(path).with_context(|| format!("open {}", path.display()))?;
        let rgb = img.to_rgb8();
        Ok(LinearImage::from_srgb_rgb8(
            rgb.width(),
            rgb.height(),
            rgb.as_raw(),
        ))
    }
}

pub fn is_raw_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let upper = ext.to_ascii_uppercase();
    supported_extensions().iter().any(|&s| s == upper)
}

pub fn is_supported_photo(path: &Path) -> bool {
    if is_raw_path(path) {
        return true;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "tif" | "tiff" | "bmp"
    )
}

/// Scan a directory (1 level + immediate subdirectories if top level has no photos)
/// and return sorted photo entries.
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
            let extension = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            let file_size_bytes = item.metadata().map(|m| m.len()).unwrap_or(0);
            entries.push(PhotoEntry {
                is_raw: is_raw_path(&path),
                path,
                file_name,
                extension,
                file_size_bytes,
            });
        }
    }

    entries.sort_by(|a, b| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()));
    Ok(entries)
}

fn intermediate_to_linear(intermediate: Intermediate) -> LinearImage {
    match intermediate {
        Intermediate::ThreeColor(pix) => {
            let w = pix.width as u32;
            let h = pix.height as u32;
            let mut flat = Vec::with_capacity((w as usize) * (h as usize) * 3);
            for rgb in pix.data {
                flat.push(rgb[0]);
                flat.push(rgb[1]);
                flat.push(rgb[2]);
            }
            LinearImage::new(w, h, flat)
        }
        Intermediate::FourColor(pix) => {
            let w = pix.width as u32;
            let h = pix.height as u32;
            let mut flat = Vec::with_capacity((w as usize) * (h as usize) * 3);
            for rgba in pix.data {
                flat.push(rgba[0]);
                flat.push(rgba[1]);
                flat.push(rgba[2]);
            }
            LinearImage::new(w, h, flat)
        }
        Intermediate::Monochrome(pix) => {
            let w = pix.width as u32;
            let h = pix.height as u32;
            let mut flat = Vec::with_capacity((w as usize) * (h as usize) * 3);
            for v in pix.data {
                flat.push(v);
                flat.push(v);
                flat.push(v);
            }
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
            Some(format!("{secs:.1}s"))
        } else {
            let denom = (1.0 / secs).round() as u32;
            Some(format!("1/{denom}s"))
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
        Some(format!("{:.0}mm", r.n as f32 / r.d as f32))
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
        format_label: ext,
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
    let w = img.width as usize;
    let h = img.height as usize;
    match orientation {
        Orientation::Normal | Orientation::Unknown => img,
        Orientation::Rotate90 => {
            let mut out = vec![0.0f32; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    let src = (y * w + x) * 3;
                    let nx = h - 1 - y;
                    let ny = x;
                    let dst = (ny * h + nx) * 3;
                    out[dst..dst + 3].copy_from_slice(&img.pixels[src..src + 3]);
                }
            }
            LinearImage::new(img.height, img.width, out)
        }
        Orientation::Rotate270 => {
            let mut out = vec![0.0f32; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    let src = (y * w + x) * 3;
                    let nx = y;
                    let ny = w - 1 - x;
                    let dst = (ny * h + nx) * 3;
                    out[dst..dst + 3].copy_from_slice(&img.pixels[src..src + 3]);
                }
            }
            LinearImage::new(img.height, img.width, out)
        }
        Orientation::Rotate180 => {
            let mut out = vec![0.0f32; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    let src = (y * w + x) * 3;
                    let nx = w - 1 - x;
                    let ny = h - 1 - y;
                    let dst = (ny * w + nx) * 3;
                    out[dst..dst + 3].copy_from_slice(&img.pixels[src..src + 3]);
                }
            }
            LinearImage::new(img.width, img.height, out)
        }
        Orientation::HorizontalFlip => {
            let mut out = vec![0.0f32; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    let src = (y * w + x) * 3;
                    let dst = (y * w + (w - 1 - x)) * 3;
                    out[dst..dst + 3].copy_from_slice(&img.pixels[src..src + 3]);
                }
            }
            LinearImage::new(img.width, img.height, out)
        }
        Orientation::VerticalFlip => {
            let mut out = vec![0.0f32; w * h * 3];
            for y in 0..h {
                let src_row = y * w * 3;
                let dst_row = (h - 1 - y) * w * 3;
                out[dst_row..dst_row + w * 3]
                    .copy_from_slice(&img.pixels[src_row..src_row + w * 3]);
            }
            LinearImage::new(img.width, img.height, out)
        }
        Orientation::Transpose => {
            let rotated = apply_orientation_linear(img, Orientation::Rotate90);
            apply_orientation_linear(rotated, Orientation::HorizontalFlip)
        }
        Orientation::Transverse => {
            let rotated = apply_orientation_linear(img, Orientation::Rotate270);
            apply_orientation_linear(rotated, Orientation::HorizontalFlip)
        }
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
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut bytes = rgba.into_raw();
    for px in bytes.chunks_exact_mut(4) {
        px.swap(0, 2); // RGBA -> BGRA for GPUI RenderImage
    }
    (w, h, bytes)
}

/// Convert raw BGRA8 bytes to a GPUI `RenderImage`.
pub fn bgra8_to_render_image(width: u32, height: u32, bgra: Vec<u8>) -> Option<gpui::RenderImage> {
    let buf: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, bgra)?;
    let frame = image::Frame::new(buf);
    Some(gpui::RenderImage::new(smallvec::SmallVec::from_elem(
        frame, 1,
    )))
}

/// Generate a small set of high-dynamic-range synthetic sample photos (16-bit PNGs)
/// so the user can test browser + editor immediately before opening a RAW folder.
pub fn ensure_demo_folder() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join("raw-gpui-proto-samples");
    std::fs::create_dir_all(&dir)?;

    let samples: [(&str, fn(f32, f32) -> [f32; 3]); 6] = [
        ("01_golden_hour_ridge.png", scene_golden_hour),
        ("02_studio_color_checker.png", scene_color_checker),
        ("03_alpine_alpenglow.png", scene_alpine),
        ("04_neon_rain_reflection.png", scene_neon),
        ("05_misty_pine_valley.png", scene_misty_valley),
        ("06_monochrome_architecture.png", scene_architecture),
    ];

    for (name, generator) in samples {
        let path = dir.join(name);
        if path.exists() {
            continue;
        }
        let w = 1600u32;
        let h = 1066u32;
        let mut pixels = vec![0.0f32; (w as usize) * (h as usize) * 3];
        for y in 0..h {
            let v = y as f32 / (h - 1) as f32;
            for x in 0..w {
                let u = x as f32 / (w - 1) as f32;
                let rgb = generator(u, v);
                let idx = ((y * w + x) as usize) * 3;
                pixels[idx] = rgb[0];
                pixels[idx + 1] = rgb[1];
                pixels[idx + 2] = rgb[2];
            }
        }
        let lin = LinearImage::new(w, h, pixels);
        let rgb8 = lin.render_rgb8(&crate::edits::EditSettings::default());
        let img = image::RgbImage::from_raw(w, h, rgb8)
            .ok_or_else(|| anyhow!("build sample image"))?;
        img.save(&path)?;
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
    // Classic 6x4 color checker chart for evaluating WB, saturation, vibrance & contrast
    let bg = [0.06, 0.06, 0.065];
    if u < 0.08 || u > 0.92 || v < 0.10 || v > 0.90 {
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
    let peak = 0.58 - 0.30 * (1.0 - ((u - 0.48) * 3.1).abs()).max(0.0)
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
        // Lake reflection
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
        let streak = 0.7 + 0.3 * (v * 120.0).sin();
        [r_m * streak, (r_c * 0.8 + r_m * 0.1) * streak, (r_c + r_m * 0.6) * streak]
    } else {
        [0.0, 0.0, 0.0]
    };
    [
        0.015 + magenta * 0.95 + amber * 0.9 + wet_road[0],
        0.018 + cyan * 0.85 + amber * 0.45 + wet_road[1],
        0.030 + magenta * 0.55 + cyan * 1.0 + wet_road[2],
    ]
}

fn scene_misty_valley(u: f32, v: f32) -> [f32; 3] {
    let fog = (-(v - 0.52).powi(2) * 18.0).exp() * 0.42;
    let layer1 = 0.44 + 0.05 * (u * 7.0).sin();
    let layer2 = 0.62 + 0.04 * (u * 9.0 + 2.0).cos();
    let base = if v < layer1 {
        [0.24, 0.31, 0.36]
    } else if v < layer2 {
        [0.06, 0.13, 0.09]
    } else {
        [0.025, 0.075, 0.045]
    };
    [base[0] + fog * 0.85, base[1] + fog * 0.92, base[2] + fog]
}

fn scene_architecture(u: f32, v: f32) -> [f32; 3] {
    let stripes = ((u * 24.0 + v * 10.0).sin() * 0.5 + 0.5).powf(2.0);
    let diag = if u * 0.8 + v * 0.5 > 0.72 { 0.14 } else { 0.65 };
    let val = 0.03 + diag * (0.35 + 0.65 * stripes);
    [val, val * 1.01, val * 1.03]
}
