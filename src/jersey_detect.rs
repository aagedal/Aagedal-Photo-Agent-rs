//! Jersey-number detection, a port of SwiftUI's `Services/JerseyDetectionService.swift`,
//! `Services/JerseyReadingMerger.swift` and the torso estimate in
//! `Services/ClothingFeatureService.swift`.
//!
//! All boxes are Vision coordinates (normalised, origin bottom-left), the convention the numbers
//! are stored in.

use crate::jersey_data::{ColorRgb, FolderJerseyData, JerseyFace, NumberDetection, VisionRect};
use crate::jersey_ocr::{OcrError, TextRecognizer};
use image::RgbaImage;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

/// The long side of the working image a jersey scan decodes (SwiftUI's high-detail working
/// image): chest numbers are only ~3% of the frame height.
pub const HIGH_DETAIL_WORKING_DIMENSION: u32 = 4096;

/// A jersey-number reading before association to a face or team (SwiftUI `RawNumber`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawNumber {
    pub value: u32,
    pub confidence: f32,
    /// Vision-normalised box in the full image.
    pub bounding_box: VisionRect,
    pub color: Option<ColorRgb>,
}

impl RawNumber {
    pub fn new(value: u32, confidence: f32, bounding_box: VisionRect) -> Self {
        Self { value, confidence, bounding_box, color: None }
    }
}

/// Extract a jersey number from an OCR string, tolerating one junk character (stylised kit
/// fonts read as "c17" or "d7") and rejecting sponsor boards, dates and scoreboards.
pub fn parse_jersey_number(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.is_empty() || chars.len() > 3 {
        return None;
    }
    if chars.iter().filter(|c| !c.is_numeric()).count() > 1 {
        return None;
    }
    let runs: Vec<&str> = trimmed.split(|c: char| !c.is_numeric()).filter(|r| !r.is_empty()).collect();
    if runs.len() != 1 || runs[0].chars().count() > 2 {
        return None;
    }
    let value: u32 = runs[0].parse().ok()?;
    (value <= 99).then_some(value)
}

/// Overlapping tiles of a `grid`×`grid` layout, each extending 15% of a tile past its cell,
/// clamped to the unit square (Vision coordinates).
pub fn tile_regions(grid: u32) -> Vec<VisionRect> {
    let t = 1.0 / grid as f64;
    let overlap = 0.15;
    let mut out = Vec::with_capacity((grid * grid) as usize);
    for r in 0..grid {
        for c in 0..grid {
            let rect = VisionRect::new(
                c as f64 * t - t * overlap,
                r as f64 * t - t * overlap,
                t * (1.0 + 2.0 * overlap),
                t * (1.0 + 2.0 * overlap),
            );
            if let Some(clamped) = rect.clamped_unit() {
                out.push(clamped);
            }
        }
    }
    out
}

/// A pixel rectangle (top-left origin), `CGRect` semantics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PixelRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Clamp `pixel_rect` (rounded outward like `CGRect.integral`) inside the image and copy the
/// tile out. Returns the tile and the clamped rect.
pub fn materialize_crop(image: &RgbaImage, pixel_rect: PixelRect) -> Option<(RgbaImage, PixelRect)> {
    let x0 = pixel_rect.x.floor().max(0.0);
    let y0 = pixel_rect.y.floor().max(0.0);
    let x1 = (pixel_rect.x + pixel_rect.w).ceil().min(image.width() as f64);
    let y1 = (pixel_rect.y + pixel_rect.h).ceil().min(image.height() as f64);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let clamped = PixelRect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    let tile = image::imageops::crop_imm(image, x0 as u32, y0 as u32, clamped.w as u32, clamped.h as u32)
        .to_image();
    Some((tile, clamped))
}

/// Run OCR on one image (the full frame or a tile) and keep plausible jersey numbers, with
/// boxes mapped into the full image via `region` (the part of the full image this input covers).
fn recognize_numbers(
    recognizer: &dyn TextRecognizer,
    image: &RgbaImage,
    region: VisionRect,
    threshold: f32,
) -> Result<Vec<RawNumber>, OcrError> {
    let full_frame = region == VisionRect::new(0.0, 0.0, 1.0, 1.0);
    let observations = if full_frame { recognizer.recognize(image)? } else { recognizer.recognize_tile(image)? };
    let mut out = Vec::new();
    for observation in observations {
        if observation.confidence < threshold {
            continue;
        }
        let Some(value) = parse_jersey_number(&observation.text) else { continue };
        let b = observation.bounding_box;
        out.push(RawNumber::new(
            value,
            observation.confidence,
            VisionRect::new(
                region.x + b.x * region.w,
                region.y + b.y * region.h,
                b.w * region.w,
                b.h * region.h,
            ),
        ));
    }
    Ok(out)
}

/// Detect jersey numbers in an EXIF-oriented working image: OCR the whole frame and the 3×3 and
/// 4×4 overlapping tiles, deduplicate, drop boxes shorter than `min_height_fraction`, then
/// sample one jersey colour per survivor. `cancel` stops between tiles.
pub fn detect_numbers(
    recognizer: &dyn TextRecognizer,
    image: &RgbaImage,
    ocr_confidence_threshold: f32,
    min_height_fraction: f64,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<RawNumber>, OcrError> {
    let mut candidates = recognize_numbers(
        recognizer,
        image,
        VisionRect::new(0.0, 0.0, 1.0, 1.0),
        ocr_confidence_threshold,
    )?;
    let iw = image.width() as f64;
    let ih = image.height() as f64;
    'grids: for &grid in recognizer.tile_grids() {
        for region in tile_regions(grid) {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                break 'grids;
            }
            let pixel = PixelRect {
                x: region.x * iw,
                y: (1.0 - region.y - region.h) * ih,
                w: region.w * iw,
                h: region.h * ih,
            };
            let Some((tile, clamped)) = materialize_crop(image, pixel) else { continue };
            let mapped = VisionRect::new(
                clamped.x / iw,
                1.0 - (clamped.y + clamped.h) / ih,
                clamped.w / iw,
                clamped.h / ih,
            );
            candidates.extend(recognize_numbers(recognizer, &tile, mapped, ocr_confidence_threshold)?);
        }
    }
    Ok(deduplicate(candidates)
        .into_iter()
        .filter(|n| n.bounding_box.h >= min_height_fraction)
        .map(|mut n| {
            n.color = sample_dominant_color(image, n.bounding_box);
            n
        })
        .collect())
}

/// Merge reads from overlapping passes. Coinciding boxes are one printed number even when the
/// values differ ("4" inside "14"); two-digit reads win, then confidence, then box area.
pub fn deduplicate(candidates: Vec<RawNumber>) -> Vec<RawNumber> {
    let mut ranked = candidates;
    // Stable sort, like Swift's `sorted(by:)` on equal keys in practice.
    ranked.sort_by(|a, b| {
        let digits = |n: &RawNumber| if n.value >= 10 { 2 } else { 1 };
        digits(b)
            .cmp(&digits(a))
            .then(b.confidence.partial_cmp(&a.confidence).unwrap_or(std::cmp::Ordering::Equal))
            .then(
                b.bounding_box
                    .area()
                    .partial_cmp(&a.bounding_box.area())
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    let mut merged: Vec<RawNumber> = Vec::new();
    for candidate in ranked {
        if !merged.iter().any(|m| boxes_coincide(&m.bounding_box, &candidate.bounding_box)) {
            merged.push(candidate);
        }
    }
    merged
}

fn boxes_coincide(a: &VisionRect, b: &VisionRect) -> bool {
    let Some(i) = a.intersection(b) else { return false };
    if a.contains_point(b.mid_x(), b.mid_y()) || b.contains_point(a.mid_x(), a.mid_y()) {
        return true;
    }
    let union = a.area() + b.area() - i.area();
    union > 0.0 && i.area() / union > 0.3
}

/// The jersey colour around a number: expand the box by 60%, downsample to 16×16 and take the
/// per-channel median (robust to the digits, logos and shadows).
pub fn sample_dominant_color(image: &RgbaImage, near: VisionRect) -> Option<ColorRgb> {
    // `expand(by: 0.6)` then SwiftUI's `clamp`, which pins the origin and trims only the far
    // edge (the size is not reduced by a negative origin).
    let dw = near.w * 0.6;
    let dh = near.h * 0.6;
    let mut r = VisionRect::new(near.x - dw / 2.0, near.y - dh / 2.0, near.w + dw, near.h + dh);
    r.x = r.x.max(0.0);
    r.y = r.y.max(0.0);
    r.w = r.w.min(1.0 - r.x);
    r.h = r.h.min(1.0 - r.y);
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let iw = image.width() as f64;
    let ih = image.height() as f64;
    let (crop, _) = materialize_crop(
        image,
        PixelRect { x: r.x * iw, y: (1.0 - r.y - r.h) * ih, w: r.w * iw, h: r.h * ih },
    )?;
    let small = image::imageops::resize(&crop, 16, 16, image::imageops::FilterType::Triangle);
    let mut rs = Vec::with_capacity(256);
    let mut gs = Vec::with_capacity(256);
    let mut bs = Vec::with_capacity(256);
    for p in small.pixels() {
        if p[3] <= 16 {
            continue;
        }
        rs.push(p[0]);
        gs.push(p[1]);
        bs.push(p[2]);
    }
    if rs.is_empty() {
        return None;
    }
    fn median(mut v: Vec<u8>) -> f64 {
        v.sort_unstable();
        v[v.len() / 2] as f64 / 255.0
    }
    Some(ColorRgb::new(median(rs), median(gs), median(bs)))
}

/// The torso under a face (SwiftUI `ClothingFeatureService.estimateTorsoRect`): 1.5 face
/// heights tall and 1.8 face widths wide, 0.2 face heights below the face, clipped to the
/// frame; `None` when less than 30% of the face size remains.
pub fn estimate_torso_rect(face: &VisionRect) -> Option<VisionRect> {
    let gap = face.h * 0.2;
    let torso_h = face.h * 1.5;
    let torso_w = face.w * 1.8;
    let torso = VisionRect::new(face.mid_x() - torso_w / 2.0, face.y - gap - torso_h, torso_w, torso_h);
    let clamped = torso.clamped_unit()?;
    (clamped.w > face.w * 0.3 && clamped.h > face.h * 0.3).then_some(clamped)
}

/// Among the torsos containing the number's centre, the one whose centre is nearest.
pub fn nearest_torso(number_box: &VisionRect, torsos: &[Option<VisionRect>]) -> Option<usize> {
    let (cx, cy) = (number_box.mid_x(), number_box.mid_y());
    let mut best: Option<(usize, f64)> = None;
    for (i, torso) in torsos.iter().enumerate() {
        let Some(t) = torso else { continue };
        if !t.contains_point(cx, cy) {
            continue;
        }
        let d = (t.mid_x() - cx).hypot(t.mid_y() - cy);
        if best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// A number read in a photo that already has faces, with the face it sits under.
#[derive(Debug, Clone, PartialEq)]
pub struct JerseyReading {
    pub raw: RawNumber,
    pub face_id: Option<String>,
}

/// Attach each number to the nearest face whose torso contains it. A face keeps only its most
/// confident number; the rest stay standalone (torsos overlap in group shots).
pub fn associate(raws: &[RawNumber], faces: &[&JerseyFace]) -> Vec<JerseyReading> {
    let torsos: Vec<Option<VisionRect>> = faces.iter().map(|f| estimate_torso_rect(&f.face_rect)).collect();
    let mut readings: Vec<JerseyReading> =
        raws.iter().map(|r| JerseyReading { raw: *r, face_id: None }).collect();
    let mut best: HashMap<usize, usize> = HashMap::new();
    for (index, raw) in raws.iter().enumerate() {
        let Some(face) = nearest_torso(&raw.bounding_box, &torsos) else { continue };
        if let Some(&current) = best.get(&face)
            && raws[current].confidence >= raw.confidence
        {
            continue;
        }
        best.insert(face, index);
    }
    for (face, index) in best {
        readings[index].face_id = Some(faces[face].id.clone());
    }
    readings
}

fn overlaps(a: &VisionRect, b: &VisionRect) -> bool {
    let Some(shared) = a.intersection(b) else { return false };
    let area = shared.area();
    area > 0.3 * (a.area() + b.area() - area)
}

/// Add jersey readings (keyed by photo file name) to a folder's data, strictly additively:
/// faces, groups, names and every existing number with its decisions stay as they were.
/// - a reading overlapping a known number box in the same photo is skipped;
/// - it goes onto its face when that face exists, has no number and is no claim's face;
/// - otherwise it becomes a standalone `NumberDetection`.
///
/// Returns how many numbers were added.
pub fn merge_readings(readings: &BTreeMap<String, Vec<JerseyReading>>, data: &mut FolderJerseyData) -> usize {
    let mut known: HashMap<String, Vec<VisionRect>> = HashMap::new();
    for n in &data.number_detections {
        known.entry(crate::jersey_data::file_name_of_url(&n.image_url)).or_default().push(n.bounding_box);
    }
    for f in &data.faces {
        if f.jersey.jersey_number.is_some()
            && let Some(b) = f.jersey.jersey_number_box
        {
            known.entry(f.file_name.clone()).or_default().push(b);
        }
    }
    let numbered: HashSet<String> = data
        .number_detections
        .iter()
        .filter_map(|n| n.associated_face_id.as_ref().map(|id| id.to_ascii_uppercase()))
        .collect();
    let mut face_index: HashMap<String, usize> = HashMap::new();
    for (i, f) in data.faces.iter().enumerate() {
        face_index.entry(f.id.to_ascii_uppercase()).or_insert(i);
    }

    let mut added = 0;
    for (file_name, photo_readings) in readings {
        let known_boxes = known.get(file_name).cloned().unwrap_or_default();
        for reading in photo_readings {
            if known_boxes.iter().any(|k| overlaps(k, &reading.raw.bounding_box)) {
                continue;
            }
            let raw = reading.raw;
            let target = reading
                .face_id
                .as_ref()
                .map(|id| id.to_ascii_uppercase())
                .and_then(|id| face_index.get(&id).copied().filter(|_| !numbered.contains(&id)))
                .filter(|&i| data.faces[i].jersey.jersey_number.is_none());
            if let Some(i) = target {
                let j = &mut data.faces[i].jersey;
                j.jersey_number = Some(raw.value);
                j.number_confidence = Some(raw.confidence);
                j.jersey_number_box = Some(raw.bounding_box);
                j.jersey_color_rgb = raw.color;
            } else {
                let mut det = NumberDetection::new(
                    data.image_url_for(file_name),
                    raw.value,
                    raw.confidence,
                    raw.bounding_box,
                );
                det.jersey_color_rgb = raw.color;
                data.number_detections.push(det);
            }
            added += 1;
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jersey_data::{FaceJersey, NumberClaimState};
    use std::path::Path;

    fn raw(value: u32, x: f64, confidence: f32) -> RawNumber {
        RawNumber::new(value, confidence, VisionRect::new(x, 0.3, 0.05, 0.05))
    }

    fn face(id: &str, file: &str) -> JerseyFace {
        JerseyFace {
            id: id.into(),
            file_name: file.into(),
            face_rect: VisionRect::new(0.4, 0.6, 0.1, 0.1),
            group_id: None,
            jersey: FaceJersey::default(),
            decisions: Default::default(),
        }
    }

    // SportsTaggingTests "Jersey OCR parsing tolerates one junk character, rejects boards and dates"
    #[test]
    fn jersey_number_parsing() {
        assert_eq!(parse_jersey_number("14"), Some(14));
        assert_eq!(parse_jersey_number(" 7 "), Some(7));
        assert_eq!(parse_jersey_number("c17"), Some(17));
        assert_eq!(parse_jersey_number("d7"), Some(7));
        assert_eq!(parse_jersey_number("#9"), Some(9));
        for bad in ["TO26", "07.06.2026", "026", "100", "ROAD", ""] {
            assert_eq!(parse_jersey_number(bad), None, "{bad}");
        }
    }

    // SportsTaggingTests "Coinciding reads collapse to the two-digit number; separate numbers survive"
    #[test]
    fn dedup_partial_reads() {
        let full = RawNumber::new(14, 1.0, VisionRect::new(0.30, 0.36, 0.025, 0.035));
        let partial = RawNumber::new(4, 1.0, VisionRect::new(0.312, 0.36, 0.012, 0.035));
        let other = RawNumber::new(7, 1.0, VisionRect::new(0.53, 0.54, 0.02, 0.03));
        let duplicate = RawNumber::new(7, 0.5, VisionRect::new(0.532, 0.541, 0.02, 0.03));
        let merged = deduplicate(vec![partial, duplicate, full, other]);
        assert_eq!(merged.len(), 2);
        let values: HashSet<u32> = merged.iter().map(|n| n.value).collect();
        assert_eq!(values, HashSet::from([14, 7]));
        assert_eq!(merged.iter().find(|n| n.value == 7).unwrap().confidence, 1.0);
    }

    // SportsTaggingTests "sampleDominantColor recovers a solid jersey colour"
    #[test]
    fn sample_solid_colour() {
        let img = RgbaImage::from_pixel(256, 256, image::Rgba([209, 26, 31, 255]));
        let c = sample_dominant_color(&img, VisionRect::new(0.4, 0.4, 0.2, 0.2)).unwrap();
        assert!(c.r > 0.6 && c.g < 0.35 && c.b < 0.35, "{c:?}");
    }

    // SportsTaggingTests "materializeCrop clamps out-of-bounds rects…"
    #[test]
    fn materialize_crop_clamps() {
        let img = RgbaImage::from_pixel(512, 512, image::Rgba([51, 102, 204, 255]));
        let (tile, clamped) =
            materialize_crop(&img, PixelRect { x: 380.4, y: 380.4, w: 140.0, h: 140.0 }).unwrap();
        assert_eq!(clamped, PixelRect { x: 380.0, y: 380.0, w: 132.0, h: 132.0 });
        assert_eq!(tile.dimensions(), (132, 132));
    }

    #[test]
    fn tiles_cover_the_frame_with_overlap() {
        let three = tile_regions(3);
        let four = tile_regions(4);
        assert_eq!(three.len() + four.len(), 25);
        let t = 1.0 / 3.0;
        assert!((three[4].x - (t - t * 0.15)).abs() < 1e-12);
        assert!((three[4].w - t * 1.3).abs() < 1e-12);
        assert_eq!(three[0].x, 0.0);
        assert!((three[0].w - (t * 1.3 - t * 0.15)).abs() < 1e-12);
    }

    #[test]
    fn torso_sits_below_the_face() {
        let f = VisionRect::new(0.4, 0.6, 0.1, 0.1);
        let t = estimate_torso_rect(&f).unwrap();
        assert!((t.y - (0.6 - 0.02 - 0.15)).abs() < 1e-12);
        assert!((t.w - 0.18).abs() < 1e-12);
        assert!((t.mid_x() - 0.45).abs() < 1e-12);
        assert!(estimate_torso_rect(&VisionRect::new(0.4, 0.0, 0.1, 0.1)).is_none());
    }

    // AddJerseyNumbersTests.faceKeepsItsMostConfidentNumber
    #[test]
    fn face_keeps_its_most_confident_number() {
        let f = face("F", "a.jpg");
        let torso = estimate_torso_rect(&f.face_rect).unwrap();
        let inside = VisionRect::new(torso.mid_x(), torso.mid_y(), 0.01, 0.01);
        let readings = associate(
            &[
                RawNumber::new(1, 0.5, inside),
                RawNumber::new(2, 1.0, inside),
                RawNumber::new(3, 1.0, VisionRect::new(0.95, 0.95, 0.01, 0.01)),
            ],
            &[&f],
        );
        let ids: Vec<Option<&str>> = readings.iter().map(|r| r.face_id.as_deref()).collect();
        assert_eq!(ids, vec![None, Some("F"), None]);
    }

    // AddJerseyNumbersTests.mergeOnlyAddsNumbersThatAreNew
    #[test]
    fn merge_only_adds_numbers_that_are_new() {
        let folder = Path::new("/tmp");
        let mut data = FolderJerseyData::empty(folder);
        data.faces = vec![face("NUMBERED", "a.jpg"), face("PLAIN", "a.jpg")];
        let mut corrected = NumberDetection::new(data.image_url_for("a.jpg"), 21, 1.0, raw(1, 0.1, 1.0).bounding_box);
        corrected.associated_face_id = Some("NUMBERED".into());
        corrected.claim_state = Some(NumberClaimState::Rejected);
        data.number_detections = vec![corrected];

        let mut readings = BTreeMap::new();
        readings.insert(
            "a.jpg".to_string(),
            vec![
                JerseyReading { raw: raw(1, 0.1, 1.0), face_id: Some("NUMBERED".into()) },
                JerseyReading { raw: raw(7, 0.5, 1.0), face_id: Some("PLAIN".into()) },
                JerseyReading { raw: raw(9, 0.7, 1.0), face_id: Some("NUMBERED".into()) },
                JerseyReading { raw: raw(4, 0.9, 1.0), face_id: Some("DELETED".into()) },
            ],
        );
        assert_eq!(merge_readings(&readings, &mut data), 3);
        let numbers: Vec<u32> = data.number_detections.iter().map(|n| n.number).collect();
        assert_eq!(numbers, vec![21, 9, 4]);
        assert_eq!(data.number_detections[0].effective_claim_state(), NumberClaimState::Rejected);
        let face_numbers: Vec<Option<u32>> = data.faces.iter().map(|f| f.jersey.jersey_number).collect();
        assert_eq!(face_numbers, vec![None, Some(7)]);

        assert_eq!(merge_readings(&readings, &mut data), 0, "scanning again adds nothing");
        assert_eq!(data.number_detections.len(), 3);
    }

    /// Mock OCR: the full frame sees a number, a sign, a low-confidence read and a tiny read;
    /// tiles see nothing.
    struct FakeOcr;
    impl TextRecognizer for FakeOcr {
        fn engine_name(&self) -> &'static str {
            "fake"
        }
        fn recognize(&self, image: &RgbaImage) -> Result<Vec<crate::jersey_ocr::TextObservation>, OcrError> {
            use crate::jersey_ocr::TextObservation;
            if image.width() == 1000 {
                Ok(vec![
                    TextObservation { text: "14".into(), confidence: 1.0, bounding_box: VisionRect::new(0.5, 0.5, 0.04, 0.05) },
                    TextObservation { text: "ROAD".into(), confidence: 1.0, bounding_box: VisionRect::new(0.1, 0.1, 0.1, 0.05) },
                    TextObservation { text: "8".into(), confidence: 0.3, bounding_box: VisionRect::new(0.2, 0.2, 0.04, 0.05) },
                    TextObservation { text: "3".into(), confidence: 1.0, bounding_box: VisionRect::new(0.8, 0.8, 0.01, 0.01) },
                ])
            } else {
                Ok(vec![])
            }
        }
    }

    #[test]
    fn detect_numbers_filters_parses_and_samples_colour() {
        let img = RgbaImage::from_pixel(1000, 800, image::Rgba([10, 200, 30, 255]));
        let found = detect_numbers(&FakeOcr, &img, 0.5, 0.02, None).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].value, 14);
        let c = found[0].color.unwrap();
        assert!(c.g > 0.7 && c.r < 0.1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apple_vision_finds_a_small_chest_number_through_tiles() {
        use crate::jersey_ocr::{AppleVisionRecognizer, test_support::draw_number};
        if !AppleVisionRecognizer.is_available() {
            return;
        }
        // A 4000×3000 frame with a "12" about 3% of the frame tall.
        let mut img = RgbaImage::from_pixel(4000, 3000, image::Rgba([235, 235, 235, 255]));
        draw_number(&mut img, "12", 1800, 1200, 13, image::Rgba([20, 20, 120, 255]));
        let img = image::imageops::blur(&img, 4.0);
        let found = detect_numbers(&AppleVisionRecognizer, &img, 0.5, 0.02, None).unwrap();
        let twelve = found.iter().find(|n| n.value == 12).unwrap_or_else(|| panic!("{found:?}"));
        let (x, y, _, _) = twelve.bounding_box.to_top_left();
        assert!((x - 0.45).abs() < 0.03 && (y - 0.4).abs() < 0.03, "{:?}", twelve.bounding_box);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod real_photo_tests {
    use super::*;

    /// Runs the full pipeline on a COPY of a real photo:
    /// `APA_JERSEY_SAMPLE_PHOTO=/tmp/copy.jpg cargo test real_photo_pipeline -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_photo_pipeline_prints_numbers() {
        let Ok(path) = std::env::var("APA_JERSEY_SAMPLE_PHOTO") else { return };
        let img = image::open(&path).unwrap();
        let img = img
            .resize(HIGH_DETAIL_WORKING_DIMENSION, HIGH_DETAIL_WORKING_DIMENSION, image::imageops::FilterType::Triangle)
            .to_rgba8();
        let started = std::time::Instant::now();
        let found =
            detect_numbers(&crate::jersey_ocr::AppleVisionRecognizer, &img, 0.5, 0.02, None).unwrap();
        eprintln!("{} numbers in {:?}", found.len(), started.elapsed());
        for n in &found {
            eprintln!("{} {:.2} {:?} {:?}", n.value, n.confidence, n.bounding_box, n.color);
        }
    }
}
