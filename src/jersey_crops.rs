//! Number crops for the review queue and face groups, a port of SwiftUI's
//! `Services/NumberCropService.swift` and its `NumberCropCache`.
//!
//! Crops come from a 1400 px EXIF-oriented decode of the photo (cached), so the photographer
//! can check what OCR read ("6" vs "8"). Boxes are Vision rects (origin bottom-left); returned
//! highlight boxes are top-left normalised inside the crop.

// Crops for the review queue UI (S11) and face groups (S15); only tests use them so far.
#![allow(dead_code)]

use crate::jersey_data::VisionRect;
use crate::jersey_detect::{PixelRect, materialize_crop};
use image::RgbaImage;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The decode size crops are taken from.
pub const SOURCE_MAX_DIMENSION: u32 = 1400;
/// Number tile side in a face group card.
pub const TILE_SIDE: u32 = 180;

fn unit() -> VisionRect {
    VisionRect::new(0.0, 0.0, 1.0, 1.0)
}

/// Vision rect → pixel rect (top-left origin) of `image`.
fn to_pixels(image: &RgbaImage, r: &VisionRect) -> PixelRect {
    let (w, h) = (image.width() as f64, image.height() as f64);
    PixelRect { x: r.x * w, y: (1.0 - r.y - r.h) * h, w: r.w * w, h: r.h * h }
}

/// The number's box padded by `padding` of its size on each side (0.6 by default), clamped.
pub fn crop(image: &RgbaImage, number_box: VisionRect, padding: f64) -> Option<RgbaImage> {
    let (px, py) = (number_box.w * padding, number_box.h * padding);
    let padded = VisionRect::new(
        number_box.x - px,
        number_box.y - py,
        number_box.w + 2.0 * px,
        number_box.h + 2.0 * py,
    );
    let Some(padded) = padded.intersection(&unit()) else { return Some(image.clone()) };
    match materialize_crop(image, to_pixels(image, &padded)) {
        Some((tile, rect)) if rect.w >= 1.0 && rect.h >= 1.0 => Some(tile),
        _ => Some(image.clone()),
    }
}

/// A wide crop around a number for the active review card, plus the number's box inside it.
#[derive(Debug, Clone)]
pub struct ContextualCrop {
    pub image: RgbaImage,
    /// Top-left normalised (0…1) rect of the number inside `image`.
    pub highlight: VisionRect,
}

/// Generous context with extra headroom above (the name and face): left/right
/// `max(2.2w, 0.11)`, above `max(2.8h, 0.14)`, below `max(1.4h, 0.07)`.
pub fn context_crop(image: &RgbaImage, b: VisionRect) -> Option<ContextualCrop> {
    let (w, h) = (image.width() as f64, image.height() as f64);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let pad_side = (b.w * 2.2).max(0.11);
    let pad_above = (b.h * 2.8).max(0.14);
    let pad_below = (b.h * 1.4).max(0.07);
    let raw = VisionRect::new(b.x - pad_side, b.y - pad_below, b.w + 2.0 * pad_side, b.h + pad_below + pad_above);
    let clamped = raw.intersection(&unit()).filter(|r| r.w > 0.001 && r.h > 0.001)?;
    let (cropped, px) = materialize_crop(image, to_pixels(image, &clamped))?;
    // The pixel-snapped crop in Vision terms, so the highlight aligns with the pixels.
    let actual = VisionRect::new(px.x / w, 1.0 - (px.y + px.h) / h, px.w / w, px.h / h);
    let highlight = VisionRect::new(
        (b.x - actual.x) / actual.w,
        (actual.max_y() - b.max_y()) / actual.h,
        b.w / actual.w,
        b.h / actual.h,
    )
    .intersection(&unit())
    .unwrap_or_default();
    Some(ContextualCrop { image: cropped, highlight })
}

/// A square, aspect-filled picture of a number for a face-group card.
pub fn tile(image: &RgbaImage, number_box: VisionRect, side: u32) -> Option<RgbaImage> {
    let cropped = crop(image, number_box, 0.6)?;
    let (cw, ch) = (cropped.width().max(1) as f64, cropped.height().max(1) as f64);
    let scale = (side as f64 / cw).max(side as f64 / ch);
    let (sw, sh) = ((cw * scale).round().max(side as f64) as u32, (ch * scale).round().max(side as f64) as u32);
    let scaled = image::imageops::resize(&cropped, sw, sh, image::imageops::FilterType::CatmullRom);
    let (x, y) = ((sw - side) / 2, (sh - side) / 2);
    Some(image::imageops::crop_imm(&scaled, x, y, side, side).to_image())
}

/// A face with its surroundings (hair above, shoulders and shirt below), for the hover preview.
#[derive(Debug, Clone)]
pub struct FaceContextCrop {
    pub image: RgbaImage,
    /// Where the face sits in `image`, top-left normalised.
    pub face_box: VisionRect,
}

/// `x = midX − 1.6w`, `w = 3.2w`, `y = minY − 2.4h`, `h = 4.2h` around a Vision face rect.
pub fn face_context(image: &RgbaImage, face: VisionRect) -> Option<FaceContextCrop> {
    if face.w <= 0.0 || face.h <= 0.0 {
        return None;
    }
    let wanted = VisionRect::new(face.mid_x() - face.w * 1.6, face.y - face.h * 2.4, face.w * 3.2, face.h * 4.2);
    let b = wanted.intersection(&unit())?;
    let cropped = crop(image, b, 0.0)?;
    let face_box = VisionRect::new((face.x - b.x) / b.w, (b.max_y() - face.max_y()) / b.h, face.w / b.w, face.h / b.h);
    Some(FaceContextCrop { image: cropped, face_box })
}

// -----------------------------------------------------------------------------
// Cache
// -----------------------------------------------------------------------------

/// A count- and byte-bounded LRU (SwiftUI uses `NSCache` limits).
struct Lru<V> {
    map: HashMap<String, (V, usize)>,
    order: VecDeque<String>,
    bytes: usize,
    count_limit: usize,
    byte_limit: usize,
}

impl<V: Clone> Lru<V> {
    fn new(count_limit: usize, byte_limit: usize) -> Self {
        Self { map: HashMap::new(), order: VecDeque::new(), bytes: 0, count_limit, byte_limit }
    }

    fn get(&mut self, key: &str) -> Option<V> {
        let value = self.map.get(key)?.0.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            let k = self.order.remove(pos).expect("position is valid");
            self.order.push_back(k);
        }
        Some(value)
    }

    fn insert(&mut self, key: String, value: V, cost: usize) {
        if let Some((_, old)) = self.map.remove(&key) {
            self.bytes -= old;
            self.order.retain(|k| k != &key);
        }
        self.bytes += cost;
        self.map.insert(key.clone(), (value, cost));
        self.order.push_back(key);
        while (self.map.len() > self.count_limit || self.bytes > self.byte_limit) && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some((_, c)) = self.map.remove(&oldest) {
                self.bytes -= c;
            }
        }
    }

    fn len(&self) -> usize {
        self.map.len()
    }
}

fn cost(image: &RgbaImage) -> usize {
    image.as_raw().len()
}

/// Decodes the 1400 px EXIF-oriented source for a photo.
pub type SourceDecoder = Arc<dyn Fn(&Path, u32) -> anyhow::Result<RgbaImage> + Send + Sync>;

struct Caches {
    crops: Lru<Arc<RgbaImage>>,
    context: Lru<Arc<ContextualCrop>>,
    tiles: Lru<Arc<RgbaImage>>,
    faces: Lru<Arc<FaceContextCrop>>,
    sources: Lru<Arc<RgbaImage>>,
}

/// Process-wide memo of number crops, keyed by photo path + modification date + size + box.
pub struct NumberCropCache {
    decode: SourceDecoder,
    caches: Mutex<Caches>,
}

impl NumberCropCache {
    pub fn new(decode: SourceDecoder) -> Self {
        const MB: usize = 1024 * 1024;
        Self {
            decode,
            caches: Mutex::new(Caches {
                crops: Lru::new(256, 32 * MB),
                context: Lru::new(128, 32 * MB),
                faces: Lru::new(64, 32 * MB),
                tiles: Lru::new(512, 48 * MB),
                sources: Lru::new(24, 64 * MB),
            }),
        }
    }

    /// `path#mtime#size`, so an edited photo is decoded again.
    pub fn file_version_key(path: &Path) -> String {
        let meta = std::fs::metadata(path).ok();
        let modified = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64());
        let size = meta.map_or(-1, |m| m.len() as i64);
        format!("{}#{modified}#{size}", path.display())
    }

    pub fn key(path: &Path, b: &VisionRect) -> String {
        let q = |v: f64| (v * 10000.0) as i64;
        format!("{}#{},{},{},{}", Self::file_version_key(path), q(b.x), q(b.y), q(b.w), q(b.h))
    }

    fn source(&self, path: &Path) -> Option<Arc<RgbaImage>> {
        let key = Self::file_version_key(path);
        if let Some(hit) = self.caches.lock().ok()?.sources.get(&key) {
            return Some(hit);
        }
        let decoded = Arc::new((self.decode)(path, SOURCE_MAX_DIMENSION).ok()?);
        if let Ok(mut c) = self.caches.lock() {
            c.sources.insert(key, Arc::clone(&decoded), cost(&decoded));
        }
        Some(decoded)
    }

    pub fn crop(&self, path: &Path, number_box: VisionRect) -> Option<Arc<RgbaImage>> {
        let key = Self::key(path, &number_box);
        if let Some(hit) = self.caches.lock().ok()?.crops.get(&key) {
            return Some(hit);
        }
        let image = Arc::new(crop(&*self.source(path)?, number_box, 0.6)?);
        if let Ok(mut c) = self.caches.lock() {
            c.crops.insert(key, Arc::clone(&image), cost(&image));
        }
        Some(image)
    }

    pub fn context_crop(&self, path: &Path, number_box: VisionRect) -> Option<Arc<ContextualCrop>> {
        let key = Self::key(path, &number_box);
        if let Some(hit) = self.caches.lock().ok()?.context.get(&key) {
            return Some(hit);
        }
        let result = Arc::new(context_crop(&*self.source(path)?, number_box)?);
        if let Ok(mut c) = self.caches.lock() {
            c.context.insert(key, Arc::clone(&result), cost(&result.image));
        }
        Some(result)
    }

    pub fn tile(&self, path: &Path, number_box: VisionRect) -> Option<Arc<RgbaImage>> {
        let key = format!("{}#tile{TILE_SIDE}", Self::key(path, &number_box));
        if let Some(hit) = self.caches.lock().ok()?.tiles.get(&key) {
            return Some(hit);
        }
        let image = Arc::new(tile(&*self.source(path)?, number_box, TILE_SIDE)?);
        if let Ok(mut c) = self.caches.lock() {
            c.tiles.insert(key, Arc::clone(&image), cost(&image));
        }
        Some(image)
    }

    pub fn face_context(&self, path: &Path, face: VisionRect) -> Option<Arc<FaceContextCrop>> {
        let key = format!("{}#face", Self::key(path, &face));
        if let Some(hit) = self.caches.lock().ok()?.faces.get(&key) {
            return Some(hit);
        }
        let result = Arc::new(face_context(&*self.source(path)?, face)?);
        if let Ok(mut c) = self.caches.lock() {
            c.faces.insert(key, Arc::clone(&result), cost(&result.image));
        }
        Some(result)
    }

    /// Number of decoded sources held (for tests and diagnostics).
    pub fn cached_source_count(&self) -> usize {
        self.caches.lock().map_or(0, |c| c.sources.len())
    }
}

/// The photo path a number crop reads from.
pub fn photo_path(folder: &Path, image_url: &str) -> PathBuf {
    folder.join(crate::jersey_data::file_name_of_url(image_url))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(size: u32) -> RgbaImage {
        RgbaImage::from_pixel(size, size, image::Rgba([26, 51, 153, 255]))
    }

    // SportsTaggingTests "NumberCropService.contextCrop includes wider context … and accurate highlight rect"
    #[test]
    fn context_crop_includes_wider_context_and_highlight_rect() {
        let image = solid(1000);
        let number_box = VisionRect::new(0.45, 0.40, 0.06, 0.06);
        let tight = crop(&image, number_box, 0.6).unwrap();
        let wide = context_crop(&image, number_box).unwrap();
        assert!(wide.image.width() > tight.width() * 2);
        assert!(wide.image.height() > tight.height() * 2);
        let h = wide.highlight;
        assert!(h.min_x() > 0.0 && h.max_x() < 1.0);
        assert!(h.min_y() > 0.0 && h.max_y() < 1.0);
        assert!(h.mid_y() > 0.5, "headroom above the number puts it below the middle: {h:?}");
    }

    #[test]
    fn crop_pads_and_tile_is_square() {
        let image = solid(1000);
        let c = crop(&image, VisionRect::new(0.5, 0.5, 0.1, 0.05), 0.6).unwrap();
        // `CGRect.integral` rounds outward, so float noise may add a pixel.
        assert!((220..=221).contains(&c.width()) && (110..=111).contains(&c.height()), "{:?}", c.dimensions());
        let t = tile(&image, VisionRect::new(0.5, 0.5, 0.1, 0.05), TILE_SIDE).unwrap();
        assert_eq!(t.dimensions(), (TILE_SIDE, TILE_SIDE));
        let f = face_context(&image, VisionRect::new(0.4, 0.5, 0.1, 0.1)).unwrap();
        assert!((f.face_box.x - (1.6 - 0.5) / 3.2).abs() < 1e-9);
        assert!(f.face_box.y > 0.0 && f.face_box.y < 0.5, "a little above the face, more below");
    }

    #[test]
    fn cache_decodes_each_source_once_and_bounds_entries() {
        let decodes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&decodes);
        let cache = NumberCropCache::new(Arc::new(move |_: &Path, _| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(solid(200))
        }));
        let path = Path::new("/nonexistent/a.jpg");
        let b = VisionRect::new(0.4, 0.4, 0.1, 0.1);
        let first = cache.crop(path, b).unwrap();
        let again = cache.crop(path, b).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        cache.tile(path, b).unwrap();
        cache.context_crop(path, b).unwrap();
        assert_eq!(decodes.load(std::sync::atomic::Ordering::SeqCst), 1);

        let mut lru: Lru<u32> = Lru::new(2, usize::MAX);
        lru.insert("a".into(), 1, 1);
        lru.insert("b".into(), 2, 1);
        assert_eq!(lru.get("a"), Some(1));
        lru.insert("c".into(), 3, 1);
        assert_eq!(lru.get("b"), None, "least recently used goes first");
        assert_eq!(lru.len(), 2);
        let mut by_bytes: Lru<u32> = Lru::new(10, 10);
        by_bytes.insert("a".into(), 1, 6);
        by_bytes.insert("b".into(), 2, 6);
        assert_eq!(by_bytes.len(), 1);
    }
}
