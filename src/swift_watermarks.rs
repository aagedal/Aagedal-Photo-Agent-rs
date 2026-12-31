//! SwiftUI's library watermarks: the shared Watermarks library (`items/<UUID>/meta.json` +
//! `image.png`) and the `aaphoto:WatermarkLayers` entries that place an asset on a photo.
//!
//! A layer's centre is stored in the sensor (XMP) frame and rendered in the output frame (the
//! crop, or the whole image when uncropped) after the EXIF orientation is applied, as
//! SwiftUI's Metal pipeline does. This app keeps the centre in that output frame.

use crate::app_paths::SharedLibrary;
use crate::edits::WatermarkLayer;
use crate::layer_id::LayerId;
use crate::swift_layers::{Fields, NS_AAPHOTO, RawItem, esc, map_point, inverse_orientation};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatermarkDimension {
    #[default]
    Width,
    Height,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatermarkUnit {
    Pixel,
    #[default]
    Percent,
}

impl WatermarkDimension {
    pub fn code(self) -> &'static str {
        match self {
            Self::Width => "width",
            Self::Height => "height",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "width" => Some(Self::Width),
            "height" => Some(Self::Height),
            _ => None,
        }
    }
}

impl WatermarkUnit {
    pub fn code(self) -> &'static str {
        match self {
            Self::Pixel => "pixel",
            Self::Percent => "percent",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "pixel" => Some(Self::Pixel),
            "percent" => Some(Self::Percent),
            _ => None,
        }
    }

    /// SwiftUI `WatermarkGeometry.sizeRange(for:)`.
    pub fn size_range(self) -> (f64, f64) {
        match self {
            Self::Percent => (1.0, 100.0),
            Self::Pixel => (8.0, 4000.0),
        }
    }

    /// SwiftUI `WatermarkGeometry.marginRange(for:)`.
    pub fn margin_range(self) -> (f64, f64) {
        match self {
            Self::Percent => (0.0, 45.0),
            Self::Pixel => (0.0, 2000.0),
        }
    }
}

/// A watermark layer that places a library asset (SwiftUI `WatermarkLayer` + `WatermarkGeometry`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryWatermark {
    pub asset_id: uuid::Uuid,
    /// Rendered centre, UV of the output frame.
    pub center_x: f64,
    pub center_y: f64,
    pub size_dimension: WatermarkDimension,
    pub size_unit: WatermarkUnit,
    pub size_value: f64,
    pub margin_unit: WatermarkUnit,
    pub margin_value: f64,
    /// Full-resolution canvas size (after this app's quarter turns, before the crop), so
    /// pixel sizes scale correctly on a downsized preview. `None` = the buffer is full size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canvas_px: Option<(u32, u32)>,
}

impl Default for LibraryWatermark {
    fn default() -> Self {
        Self {
            asset_id: uuid::Uuid::nil(),
            center_x: 1.0,
            center_y: 1.0,
            size_dimension: WatermarkDimension::Width,
            size_unit: WatermarkUnit::Percent,
            size_value: 20.0,
            margin_unit: WatermarkUnit::Percent,
            margin_value: 10.0,
            canvas_px: None,
        }
    }
}

impl LibraryWatermark {
    /// SwiftUI `renderedHalfExtentUV`.
    pub fn half_extent_uv(&self, asset_aspect: f64, image_w: f64, image_h: f64) -> (f64, f64) {
        if image_w <= 0.0 || image_h <= 0.0 || asset_aspect <= 0.0 {
            return (0.0, 0.0);
        }
        let v = self.size_value.max(0.0);
        let (w, h) = match (self.size_dimension, self.size_unit) {
            (WatermarkDimension::Width, WatermarkUnit::Pixel) => (v, v / asset_aspect),
            (WatermarkDimension::Width, WatermarkUnit::Percent) => {
                let w = image_w * v / 100.0;
                (w, w / asset_aspect)
            }
            (WatermarkDimension::Height, WatermarkUnit::Pixel) => (v * asset_aspect, v),
            (WatermarkDimension::Height, WatermarkUnit::Percent) => {
                let h = image_h * v / 100.0;
                (h * asset_aspect, h)
            }
        };
        (w / image_w / 2.0, h / image_h / 2.0)
    }

    /// SwiftUI `marginInsetUV`.
    pub fn margin_inset_uv(&self, image_w: f64, image_h: f64) -> (f64, f64) {
        if image_w <= 0.0 || image_h <= 0.0 {
            return (0.0, 0.0);
        }
        let m = self.margin_value.max(0.0);
        match self.margin_unit {
            WatermarkUnit::Pixel => (m / image_w, m / image_h),
            WatermarkUnit::Percent => (m / 100.0, m / 100.0),
        }
    }

    /// SwiftUI `safeAreaRect`: where the centre may sit without crossing the margin.
    pub fn safe_area(&self, asset_aspect: f64, image_w: f64, image_h: f64) -> (f64, f64, f64, f64) {
        let (hx, hy) = self.half_extent_uv(asset_aspect, image_w, image_h);
        let (mx, my) = self.margin_inset_uv(image_w, image_h);
        let (mut x0, mut x1) = (mx + hx, 1.0 - mx - hx);
        let (mut y0, mut y1) = (my + hy, 1.0 - my - hy);
        if x0 > x1 {
            (x0, x1) = (0.5, 0.5);
        }
        if y0 > y1 {
            (y0, y1) = (0.5, 0.5);
        }
        (x0, x1, y0, y1)
    }

    /// Clamps the centre into the safe area (SwiftUI clamps drags the same way).
    pub fn clamp_center(&mut self, asset_aspect: f64, image_w: f64, image_h: f64) {
        let (x0, x1, y0, y1) = self.safe_area(asset_aspect, image_w, image_h);
        self.center_x = self.center_x.clamp(x0, x1);
        self.center_y = self.center_y.clamp(y0, y1);
    }
}

// ---------------------------------------------------------------------------------------------
// The library
// ---------------------------------------------------------------------------------------------

/// One `meta.json` record of the Watermarks library (SwiftUI `WatermarkAsset`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryAsset {
    pub id: uuid::Uuid,
    pub name: String,
    pub pixel_width: i64,
    pub pixel_height: i64,
    #[serde(default)]
    pub default_size_dimension: WatermarkDimension,
    #[serde(default)]
    pub default_size_unit: WatermarkUnit,
    #[serde(default = "default_size_value")]
    pub default_size_value: f64,
    #[serde(default)]
    pub default_margin_unit: WatermarkUnit,
    #[serde(default = "default_margin_value")]
    pub default_margin_value: f64,
}

fn default_size_value() -> f64 {
    20.0
}

fn default_margin_value() -> f64 {
    10.0
}

impl LibraryAsset {
    pub fn aspect(&self) -> f64 {
        if self.pixel_height > 0 {
            self.pixel_width as f64 / self.pixel_height as f64
        } else {
            1.0
        }
    }

    /// A new layer placing this asset with its default placement (SwiftUI `addWatermarkLayer`):
    /// bottom-right inside the margin.
    pub fn new_layer(&self, index: usize, canvas_px: Option<(u32, u32)>, output_px: (f64, f64)) -> WatermarkLayer {
        let mut lib = LibraryWatermark {
            asset_id: self.id,
            size_dimension: self.default_size_dimension,
            size_unit: self.default_size_unit,
            size_value: self.default_size_value,
            margin_unit: self.default_margin_unit,
            margin_value: self.default_margin_value,
            canvas_px,
            ..Default::default()
        };
        lib.clamp_center(self.aspect(), output_px.0, output_px.1);
        WatermarkLayer {
            id: LayerId::new(),
            name: format!("Watermark {}", index + 1),
            enabled: true,
            text: String::new(),
            image_path: None,
            opacity: 1.0,
            library: Some(lib),
            ..Default::default()
        }
    }
}

fn items_dir() -> PathBuf {
    SharedLibrary::Watermarks.dir().join("items")
}

/// `items/<UUID>/image.png` of an asset (may be an iCloud placeholder or missing).
pub fn asset_image_path(id: uuid::Uuid) -> PathBuf {
    items_dir().join(id.to_string().to_uppercase()).join("image.png")
}

/// The library's assets, sorted by name. Tombstoned (`<UUID>.deleted`) items are skipped.
/// Re-listed at most every two seconds: the Develop inspector asks on every frame.
pub fn library_assets() -> Arc<Vec<LibraryAsset>> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, PathBuf, Arc<Vec<LibraryAsset>>)>> = Mutex::new(None);
    let dir = items_dir();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, cached_dir, assets)) = cache.as_ref()
        && *cached_dir == dir
        && at.elapsed() < Duration::from_secs(2)
    {
        return assets.clone();
    }
    let assets = Arc::new(list_assets(&dir));
    *cache = Some((Instant::now(), dir, assets.clone()));
    assets
}

/// A library asset by id.
pub fn library_asset(id: uuid::Uuid) -> Option<LibraryAsset> {
    library_assets().iter().find(|a| a.id == id).cloned()
}

pub fn list_assets(items: &Path) -> Vec<LibraryAsset> {
    let Ok(entries) = std::fs::read_dir(items) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    let mut deleted = std::collections::HashSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".deleted") {
            if let Ok(u) = uuid::Uuid::parse_str(id) {
                deleted.insert(u);
            }
        } else if path.is_dir()
            && let Ok(u) = uuid::Uuid::parse_str(&name)
        {
            dirs.push((u, path));
        }
    }
    let mut out: Vec<LibraryAsset> = dirs
        .into_iter()
        .filter(|(u, _)| !deleted.contains(u))
        .filter_map(|(u, dir)| {
            let bytes = std::fs::read(dir.join("meta.json")).ok()?;
            let asset: LibraryAsset = serde_json::from_slice(&bytes).ok()?;
            (asset.id == u).then_some(asset)
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// Decoded asset image (cached by path and modification time).
pub fn load_asset_image(id: uuid::Uuid) -> Option<Arc<image::RgbaImage>> {
    crate::edits::load_watermark_logo_cached(&asset_image_path(id))
}

/// True when the asset's PNG is on disk (not missing, not an undownloaded iCloud file).
pub fn asset_available(id: uuid::Uuid) -> bool {
    asset_image_path(id).is_file()
}

// ---------------------------------------------------------------------------------------------
// XMP
// ---------------------------------------------------------------------------------------------

/// SwiftUI `parseWatermarkLayers` for one entry. `None` without a valid `AssetID`.
pub fn parse_watermark(item: &RawItem, index: usize, orientation: u16) -> Option<WatermarkLayer> {
    let f = Fields::of(&item.node);
    let text = |k: &str| f.text(NS_AAPHOTO, k);
    let num = |k: &str| text(k).and_then(|t| t.trim().parse::<f64>().ok()).filter(|v| v.is_finite());
    let asset_id = uuid::Uuid::parse_str(text("AssetID")?.trim()).ok()?;
    let id = text("ID")
        .and_then(|t| uuid::Uuid::parse_str(t.trim()).ok())
        .map(LayerId)
        .unwrap_or_else(|| LayerId::from_seed(&item.raw));
    let mut lib = LibraryWatermark { asset_id, ..Default::default() };
    let (sx, sy) = (num("CenterX").unwrap_or(lib.center_x), num("CenterY").unwrap_or(lib.center_y));
    (lib.center_x, lib.center_y) = map_point(sx, sy, orientation);
    if let Some(d) = text("SizeDimension").and_then(WatermarkDimension::parse) {
        lib.size_dimension = d;
    }
    if let Some(u) = text("SizeUnit").and_then(WatermarkUnit::parse) {
        lib.size_unit = u;
    }
    lib.size_value = num("SizeValue").unwrap_or(lib.size_value);
    if let Some(u) = text("MarginUnit").and_then(WatermarkUnit::parse) {
        lib.margin_unit = u;
    }
    lib.margin_value = num("MarginValue").unwrap_or(lib.margin_value);
    Some(WatermarkLayer {
        id,
        name: text("Name").map(str::to_string).unwrap_or_else(|| format!("Watermark {}", index + 1)),
        enabled: text("Enabled").map(|t| t.trim().eq_ignore_ascii_case("true")).unwrap_or(true),
        text: String::new(),
        image_path: None,
        opacity: num("Opacity").map(|v| v.clamp(0.0, 1.0)).unwrap_or(1.0) as f32,
        library: Some(lib),
        ..Default::default()
    })
}

/// SwiftUI `applyWatermarkLayers` for one layer, as an `rdf:li`.
pub fn encode_watermark(w: &WatermarkLayer, orientation: u16) -> Option<String> {
    let lib = w.library.as_ref()?;
    let (sx, sy) = map_point(lib.center_x, lib.center_y, inverse_orientation(orientation));
    let unsigned = |v: f64, p: usize| {
        let s = format!("{v:.p$}");
        if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') { s[1..].to_string() } else { s }
    };
    let fields = [
        ("ID", w.id.to_string()),
        ("Name", w.name.clone()),
        ("Enabled", if w.enabled { "True" } else { "False" }.to_string()),
        ("AssetID", lib.asset_id.to_string().to_uppercase()),
        ("CenterX", unsigned(sx, 6)),
        ("CenterY", unsigned(sy, 6)),
        ("SizeDimension", lib.size_dimension.code().to_string()),
        ("SizeUnit", lib.size_unit.code().to_string()),
        ("SizeValue", unsigned(lib.size_value, 4)),
        ("MarginUnit", lib.margin_unit.code().to_string()),
        ("MarginValue", unsigned(lib.margin_value, 4)),
        ("Opacity", unsigned(w.opacity as f64, 4)),
    ];
    let mut out = String::from("     <rdf:li>\n      <rdf:Description");
    for (k, v) in fields {
        out.push_str(&format!("\n       aaphoto:{k}=\"{}\"", esc(&v)));
    }
    out.push_str("/>\n     </rdf:li>\n");
    Some(out)
}

// ---------------------------------------------------------------------------------------------
// Render
// ---------------------------------------------------------------------------------------------

/// Draws the enabled library watermarks onto a display-encoded BGRA8 buffer. `crop` is the
/// crop the buffer was cut to (`None` when it shows the whole canvas). Returns how many enabled
/// layers could not be drawn (asset missing or not downloaded).
pub fn render_library_watermarks(
    bgra: &mut [u8],
    w: usize,
    h: usize,
    layers: &[WatermarkLayer],
    crop: Option<crate::edits::CropRect>,
) -> usize {
    let mut missing = 0;
    if w == 0 || h == 0 {
        return 0;
    }
    for layer in layers.iter().filter(|l| l.enabled) {
        let Some(lib) = layer.library.as_ref() else { continue };
        let Some(img) = load_asset_image(lib.asset_id) else {
            missing += 1;
            continue;
        };
        let (iw, ih) = img.dimensions();
        if iw == 0 || ih == 0 {
            missing += 1;
            continue;
        }
        // Size against the full-resolution output, then scale to this buffer.
        let (out_w, out_h) = match lib.canvas_px {
            Some((cw, ch)) => {
                let (fw, fh) = crop.map(|c| (c.w as f64, c.h as f64)).unwrap_or((1.0, 1.0));
                ((cw as f64 * fw).max(1.0), (ch as f64 * fh).max(1.0))
            }
            None => (w as f64, h as f64),
        };
        let (hx, hy) = lib.half_extent_uv(iw as f64 / ih as f64, out_w, out_h);
        let opacity = layer.opacity.clamp(0.0, 1.0);
        if hx <= 0.0 || hy <= 0.0 || opacity <= 0.0 {
            continue;
        }
        let (x0, x1) = ((lib.center_x - hx) * w as f64, (lib.center_x + hx) * w as f64);
        let (y0, y1) = ((lib.center_y - hy) * h as f64, (lib.center_y + hy) * h as f64);
        let px0 = x0.floor().max(0.0) as usize;
        let px1 = (x1.ceil().min(w as f64)).max(0.0) as usize;
        let py0 = y0.floor().max(0.0) as usize;
        let py1 = (y1.ceil().min(h as f64)).max(0.0) as usize;
        let sample = |u: f64, v: f64| -> [f32; 4] {
            let x = (u * iw as f64 - 0.5).clamp(0.0, (iw - 1) as f64);
            let y = (v * ih as f64 - 0.5).clamp(0.0, (ih - 1) as f64);
            let (xa, ya) = (x.floor() as u32, y.floor() as u32);
            let (xb, yb) = ((xa + 1).min(iw - 1), (ya + 1).min(ih - 1));
            let (tx, ty) = ((x - xa as f64) as f32, (y - ya as f64) as f32);
            let mut acc = [0f32; 4];
            for (px, py, wgt) in [
                (xa, ya, (1.0 - tx) * (1.0 - ty)),
                (xb, ya, tx * (1.0 - ty)),
                (xa, yb, (1.0 - tx) * ty),
                (xb, yb, tx * ty),
            ] {
                let p = img.get_pixel(px, py).0;
                let a = p[3] as f32 / 255.0;
                // Premultiplied, like SwiftUI's texture upload.
                acc[0] += p[0] as f32 * a * wgt;
                acc[1] += p[1] as f32 * a * wgt;
                acc[2] += p[2] as f32 * a * wgt;
                acc[3] += a * wgt;
            }
            acc
        };
        for py in py0..py1 {
            let v = ((py as f64 + 0.5) - y0) / (y1 - y0);
            if !(0.0..=1.0).contains(&v) {
                continue;
            }
            for px in px0..px1 {
                let u = ((px as f64 + 0.5) - x0) / (x1 - x0);
                if !(0.0..=1.0).contains(&u) {
                    continue;
                }
                let [r, g, b, a] = sample(u, v);
                let a = a * opacity;
                if a <= 0.0005 {
                    continue;
                }
                let o = (py * w + px) * 4;
                let inv = 1.0 - a;
                bgra[o] = (b * opacity + bgra[o] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                bgra[o + 1] = (g * opacity + bgra[o + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                bgra[o + 2] = (r * opacity + bgra[o + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    missing
}

/// Enabled library watermarks whose asset can't be drawn on this Mac.
pub fn unrenderable_watermarks(layers: &[WatermarkLayer]) -> usize {
    layers
        .iter()
        .filter(|l| l.enabled)
        .filter_map(|l| l.library.as_ref())
        .filter(|lib| !asset_available(lib.asset_id))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_extent_matches_swift() {
        let lib = LibraryWatermark { size_value: 20.0, ..Default::default() };
        let (hx, hy) = lib.half_extent_uv(2.0, 6000.0, 4000.0);
        assert!((hx - 0.1).abs() < 1e-12);
        assert!((hy - 1200.0 / 2.0 / 2.0 / 4000.0).abs() < 1e-12);
        let px = LibraryWatermark {
            size_dimension: WatermarkDimension::Height,
            size_unit: WatermarkUnit::Pixel,
            size_value: 400.0,
            ..Default::default()
        };
        let (hx, hy) = px.half_extent_uv(1.5, 6000.0, 4000.0);
        assert!((hx - 600.0 / 6000.0 / 2.0).abs() < 1e-12);
        assert!((hy - 400.0 / 4000.0 / 2.0).abs() < 1e-12);
        let mut c = LibraryWatermark::default();
        c.clamp_center(2.0, 6000.0, 4000.0);
        assert!((c.center_x - 0.8).abs() < 1e-9, "{}", c.center_x);
    }

    #[test]
    fn library_listing_skips_tombstones() {
        let dir = crate::test_support::TempDir::new("wm_library");
        let a = uuid::Uuid::new_v4();
        let b = uuid::Uuid::new_v4();
        for (id, name) in [(a, "Logo"), (b, "Gone")] {
            let d = dir.path().join(id.to_string().to_uppercase());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(
                d.join("meta.json"),
                format!(
                    r#"{{"id":"{}","name":"{name}","pixelWidth":200,"pixelHeight":100,"createdAt":0,"updatedAt":0}}"#,
                    id.to_string().to_uppercase()
                ),
            )
            .unwrap();
        }
        std::fs::write(dir.path().join(format!("{}.deleted", b.to_string().to_uppercase())), "{}").unwrap();
        let assets = list_assets(dir.path());
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].name, "Logo");
        assert_eq!(assets[0].default_size_value, 20.0);
        assert!((assets[0].aspect() - 2.0).abs() < 1e-12);

        // A new layer starts bottom right, inside the margin, with the asset's defaults.
        let layer = assets[0].new_layer(1, Some((3000, 2000)), (3000.0, 2000.0));
        let lib = layer.library.as_ref().unwrap();
        assert_eq!(layer.name, "Watermark 2");
        assert_eq!((lib.asset_id, lib.canvas_px), (a, Some((3000, 2000))));
        assert!((lib.center_x - 0.8).abs() < 1e-9, "{}", lib.center_x);
        assert!((lib.center_y - (1.0 - 0.1 - 0.075)).abs() < 1e-9, "{}", lib.center_y);
        assert_eq!(layer.opacity, 1.0);
    }
}
