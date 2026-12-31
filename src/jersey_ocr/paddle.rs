//! PaddleOCR through ONNX Runtime (gap item S20): the jersey number engine on Linux and
//! Windows, and an option on macOS (Apple Vision stays the default there).
//!
//! Three pinned Apache-2.0 files are downloaded on demand into the models folder (about
//! 12.6 MB): the PP-OCRv4 mobile text detector (DBNet), the English PP-OCRv5 mobile recogniser
//! (CTC) and its dictionary. Nothing is bundled.
//!
//! Pipeline, all plain Rust:
//! 1. detection input: long side ≤ `limit`, both sides multiples of 32, BGR, ImageNet mean/std,
//!    NCHW f32;
//! 2. DB postprocessing: probability > 0.3, 4-connected components, mean probability ≥ 0.5,
//!    unclip by `area × 1.5 / perimeter`, boxes under 3 px dropped (jersey digits are upright,
//!    so boxes stay axis-aligned);
//! 3. recognition input: each box cropped from the source at full resolution, height H (from
//!    the model, 48 when dynamic), width ≤ 320 padded with zeros, `(x/255 − 0.5)/0.5`;
//! 4. CTC greedy decoding (blank 0, `dict[i−1]`, past the dictionary a space);
//! 5. confidence calibrated to Vision's scale so the shared 0.5 threshold and the 0.75
//!    "uncertain" mark keep their meaning.

use super::{OcrError, TextObservation, TextRecognizer};
use crate::ai_masking::{AiMaskDownloadProgress, AiMaskModelArtifact};
use crate::jersey_data::VisionRect;
use anyhow::{Result, anyhow};
use image::RgbaImage;
use ort::session::Session;
use ort::value::TensorRef;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub const DET_FILENAME: &str = "jersey_ocr_det_ppocrv4.onnx";
pub const REC_FILENAME: &str = "jersey_ocr_rec_en_ppocrv5.onnx";
pub const DICT_FILENAME: &str = "jersey_ocr_rec_en_dict.txt";

/// The pinned model files (§3.0.B of the sports gap report).
pub static JERSEY_OCR_ARTIFACTS: [AiMaskModelArtifact; 3] = [
    AiMaskModelArtifact {
        title: "PP-OCRv4 mobile text detector",
        filename: DET_FILENAME,
        download_url: "https://huggingface.co/SWHL/RapidOCR/resolve/1cfba2e90fc938db55889873735088de210cc173/PP-OCRv4/ch_PP-OCRv4_det_infer.onnx",
        byte_count: 4_745_517,
        sha256: "d2a7720d45a54257208b1e13e36a8479894cb74155a5efe29462512d42f49da9",
    },
    AiMaskModelArtifact {
        title: "PP-OCRv5 mobile English recogniser",
        filename: REC_FILENAME,
        download_url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/7b02d0a30a07ba2b92ad1ff5a8941ae2c633de65/languages/english/rec.onnx",
        byte_count: 7_830_888,
        sha256: "4e16deb22c4da6468bdca539b2cd3c8687825538b67109177c47d359ab994cd7",
    },
    AiMaskModelArtifact {
        title: "PP-OCRv5 English dictionary",
        filename: DICT_FILENAME,
        download_url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/7b02d0a30a07ba2b92ad1ff5a8941ae2c633de65/languages/english/dict.txt",
        byte_count: 1_416,
        sha256: "e025a66d31f327ba0c232e03f407ae8d105e1e709e7ccb3f408aa778c24e70d6",
    },
];

/// Detection limit for the whole frame and for tiles.
pub const FULL_FRAME_LIMIT: usize = 2048;
pub const TILE_LIMIT: usize = 1536;
/// Tile grid after the full frame: DBNet finds small text well, so 2×2 replaces Vision's
/// 3×3 + 4×4.
pub const TILE_GRIDS: &[u32] = &[2];

const DB_THRESHOLD: f32 = 0.3;
const DB_BOX_THRESHOLD: f32 = 0.5;
const DB_UNCLIP_RATIO: f32 = 1.5;
const DB_MIN_SIDE: usize = 3;
const DET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const DET_STD: [f32; 3] = [0.229, 0.224, 0.225];
const REC_DEFAULT_HEIGHT: usize = 48;
const REC_MAX_WIDTH: usize = 320;
/// `confidence = clamp((raw − CAL_OFFSET) / CAL_SCALE, 0, 1)`: raw 0.725 is Vision's 0.5
/// (accepted) and raw 0.84 its 0.75 (no longer "hard to read").
const CAL_OFFSET: f32 = 0.5;
const CAL_SCALE: f32 = 0.45;

// ── Files ───────────────────────────────────────────────────────────────────────────────────

/// All three files are in the models folder at their pinned size.
pub fn is_installed() -> bool {
    let dir = crate::face_models::models_dir();
    JERSEY_OCR_ARTIFACTS.iter().all(|a| {
        std::fs::metadata(dir.join(a.filename)).is_ok_and(|m| m.is_file() && m.len() == a.byte_count)
    })
}

/// The download size of the three files.
pub fn total_bytes() -> u64 {
    JERSEY_OCR_ARTIFACTS.iter().map(|a| a.byte_count).sum()
}

/// Download and verify the files (skipping verified ones), then drop any loaded engine.
pub fn download(cancel: &AtomicBool, progress: Option<&AiMaskDownloadProgress>) -> Result<()> {
    crate::ai_masking::download_and_verify_artifacts(&JERSEY_OCR_ARTIFACTS, cancel, progress)?;
    unload();
    Ok(())
}

/// Remove the files and unload the engine.
pub fn remove() -> Result<()> {
    unload();
    let dir = crate::face_models::models_dir();
    for a in &JERSEY_OCR_ARTIFACTS {
        let path = dir.join(a.filename);
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| anyhow!("remove {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// A download started from Settings, polled by its UI.
pub struct DownloadJob {
    pub progress: AiMaskDownloadProgress,
    pub cancel: AtomicBool,
    result: Mutex<Option<std::result::Result<(), String>>>,
}

impl DownloadJob {
    /// `None` while running.
    pub fn result(&self) -> Option<std::result::Result<(), String>> {
        self.result.lock().ok().and_then(|r| r.clone())
    }

    pub fn fraction(&self) -> f32 {
        (self.progress.downloaded_bytes() as f64 / total_bytes().max(1) as f64).clamp(0.0, 1.0) as f32
    }
}

fn job_slot() -> &'static Mutex<Option<Arc<DownloadJob>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<DownloadJob>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// The running (or last finished) download.
pub fn current_download() -> Option<Arc<DownloadJob>> {
    job_slot().lock().ok().and_then(|s| s.clone())
}

/// Start downloading on a worker thread, unless a download is already running.
pub fn start_download() -> Arc<DownloadJob> {
    let mut slot = job_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(job) = slot.as_ref()
        && job.result().is_none()
    {
        return Arc::clone(job);
    }
    let job = Arc::new(DownloadJob {
        progress: AiMaskDownloadProgress::default(),
        cancel: AtomicBool::new(false),
        result: Mutex::new(None),
    });
    *slot = Some(Arc::clone(&job));
    let worker = Arc::clone(&job);
    std::thread::spawn(move || {
        let result = download(&worker.cancel, Some(&worker.progress)).map_err(|e| e.to_string());
        if let Ok(mut r) = worker.result.lock() {
            *r = Some(result);
        }
    });
    job
}

/// Forget a finished download (its message has been shown).
pub fn clear_finished_download() {
    if let Ok(mut slot) = job_slot().lock()
        && slot.as_ref().is_some_and(|j| j.result().is_some())
    {
        *slot = None;
    }
}

// ── Engine ──────────────────────────────────────────────────────────────────────────────────

struct Engine {
    det: Mutex<Session>,
    rec: Mutex<Session>,
    dict: Vec<String>,
    rec_height: usize,
}

fn engine_slot() -> &'static RwLock<Option<Arc<Engine>>> {
    static SLOT: OnceLock<RwLock<Option<Arc<Engine>>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

fn unload() {
    if let Ok(mut slot) = engine_slot().write() {
        *slot = None;
    }
}

/// CPU sessions: the models take any input size, which the CoreML provider handles poorly.
fn build_session(path: &std::path::Path) -> Result<Session> {
    let env = crate::face_models::ort_environment()?;
    let threads = std::thread::available_parallelism().map(|n| n.get().clamp(1, 4)).unwrap_or(2);
    Session::builder(env)
        .map_err(|e| anyhow!("ORT session builder: {e}"))?
        .with_intra_threads(threads)
        .map_err(|e| anyhow!("ORT intra_threads: {e}"))?
        .commit_from_file(path)
        .map_err(|e| anyhow!("load ONNX model {}: {e}", path.display()))
}

fn engine() -> std::result::Result<Arc<Engine>, OcrError> {
    if let Ok(slot) = engine_slot().read()
        && let Some(engine) = slot.as_ref()
    {
        return Ok(Arc::clone(engine));
    }
    if !is_installed() {
        return Err(OcrError::Unavailable);
    }
    let mut slot = engine_slot().write().map_err(|_| OcrError::Failed("engine lock poisoned".into()))?;
    if let Some(engine) = slot.as_ref() {
        return Ok(Arc::clone(engine));
    }
    let dir = crate::face_models::models_dir();
    let failed = |e: anyhow::Error| OcrError::Failed(e.to_string());
    let det = build_session(&dir.join(DET_FILENAME)).map_err(failed)?;
    let rec = build_session(&dir.join(REC_FILENAME)).map_err(failed)?;
    let dict = parse_dictionary(
        &std::fs::read_to_string(dir.join(DICT_FILENAME)).map_err(|e| OcrError::Failed(e.to_string()))?,
    );
    let rec_height = rec
        .inputs()
        .first()
        .and_then(|i| i.dtype().tensor_shape().and_then(|s| s.get(2).copied()))
        .filter(|h| *h > 0)
        .map_or(REC_DEFAULT_HEIGHT, |h| h as usize);
    let engine = Arc::new(Engine { det: Mutex::new(det), rec: Mutex::new(rec), dict, rec_height });
    *slot = Some(Arc::clone(&engine));
    Ok(engine)
}

/// PaddleOCR mobile through ONNX Runtime.
#[derive(Debug, Default, Clone, Copy)]
pub struct PaddleRecognizer;

impl PaddleRecognizer {
    fn run(&self, image: &RgbaImage, limit: usize) -> std::result::Result<Vec<TextObservation>, OcrError> {
        let (w, h) = image.dimensions();
        if w < 8 || h < 8 {
            return Ok(Vec::new());
        }
        let engine = engine()?;
        let failed = |e: String| OcrError::Failed(e);
        let (input, dw, dh) = det_preprocess(image, limit);
        let prob = {
            let tensor = TensorRef::from_array_view(([1usize, 3, dh, dw], input.as_slice()))
                .map_err(|e| failed(format!("detector input: {e}")))?;
            let mut det = engine.det.lock().map_err(|_| failed("detector lock poisoned".into()))?;
            let outputs = det.run(ort::inputs![tensor]).map_err(|e| failed(format!("detector: {e}")))?;
            let (_, slice) =
                outputs[0].try_extract_tensor::<f32>().map_err(|e| failed(format!("detector output: {e}")))?;
            if slice.len() < dw * dh {
                return Err(failed("detector output is smaller than its input".into()));
            }
            slice[..dw * dh].to_vec()
        };
        let boxes = db_postprocess(&prob, dw, dh);
        let (sx, sy) = (w as f32 / dw as f32, h as f32 / dh as f32);
        let mut out = Vec::new();
        for b in boxes {
            let x0 = ((b.x0 * sx).floor().max(0.0) as u32).min(w - 1);
            let y0 = ((b.y0 * sy).floor().max(0.0) as u32).min(h - 1);
            let x1 = ((b.x1 * sx).ceil() as u32).clamp(x0 + 1, w);
            let y1 = ((b.y1 * sy).ceil() as u32).clamp(y0 + 1, h);
            let crop = image::imageops::crop_imm(image, x0, y0, x1 - x0, y1 - y0).to_image();
            let (input, rw) = rec_preprocess(&crop, engine.rec_height, REC_MAX_WIDTH);
            let decoded = {
                let tensor = TensorRef::from_array_view(([1usize, 3, engine.rec_height, rw], input.as_slice()))
                    .map_err(|e| failed(format!("recogniser input: {e}")))?;
                let mut rec = engine.rec.lock().map_err(|_| failed("recogniser lock poisoned".into()))?;
                let outputs = rec.run(ort::inputs![tensor]).map_err(|e| failed(format!("recogniser: {e}")))?;
                let (shape, slice) =
                    outputs[0].try_extract_tensor::<f32>().map_err(|e| failed(format!("recogniser output: {e}")))?;
                let classes = shape.last().copied().unwrap_or(0).max(0) as usize;
                if classes == 0 {
                    continue;
                }
                ctc_decode(slice, slice.len() / classes, classes, &engine.dict)
            };
            let Some((text, raw)) = decoded else { continue };
            out.push(TextObservation {
                text,
                confidence: calibrate(raw),
                bounding_box: VisionRect::new(
                    x0 as f64 / w as f64,
                    1.0 - y1 as f64 / h as f64,
                    (x1 - x0) as f64 / w as f64,
                    (y1 - y0) as f64 / h as f64,
                ),
            });
        }
        Ok(out)
    }
}

impl TextRecognizer for PaddleRecognizer {
    fn engine_name(&self) -> &'static str {
        "PaddleOCR"
    }

    fn is_available(&self) -> bool {
        is_installed()
    }

    fn tile_grids(&self) -> &'static [u32] {
        TILE_GRIDS
    }

    fn recognize(&self, image: &RgbaImage) -> std::result::Result<Vec<TextObservation>, OcrError> {
        self.run(image, FULL_FRAME_LIMIT)
    }

    fn recognize_tile(&self, image: &RgbaImage) -> std::result::Result<Vec<TextObservation>, OcrError> {
        self.run(image, TILE_LIMIT)
    }
}

// ── Pre- and postprocessing (pure) ──────────────────────────────────────────────────────────

/// The detector's input size: long side at most `limit`, both sides rounded to multiples of 32
/// (`DetResizeForTest`, limit type "max").
pub(crate) fn det_input_size(w: u32, h: u32, limit: usize) -> (usize, usize) {
    let long = w.max(h) as f32;
    let ratio = if long > limit as f32 { limit as f32 / long } else { 1.0 };
    let round32 = |v: f32| (((v * ratio) / 32.0).round() as usize * 32).max(32);
    (round32(w as f32), round32(h as f32))
}

/// Detector input: resized, BGR, ImageNet-normalised, NCHW. Returns the data and its size.
pub(crate) fn det_preprocess(image: &RgbaImage, limit: usize) -> (Vec<f32>, usize, usize) {
    let (dw, dh) = det_input_size(image.width(), image.height(), limit);
    let resized = if (dw as u32, dh as u32) == image.dimensions() {
        image.clone()
    } else {
        image::imageops::resize(image, dw as u32, dh as u32, image::imageops::FilterType::Triangle)
    };
    let plane = dw * dh;
    let mut out = vec![0.0f32; 3 * plane];
    for (i, p) in resized.pixels().enumerate() {
        // BGR, as PaddleOCR reads with OpenCV; the mean/std follow the channel index.
        let bgr = [p[2], p[1], p[0]];
        for c in 0..3 {
            out[c * plane + i] = (bgr[c] as f32 / 255.0 - DET_MEAN[c]) / DET_STD[c];
        }
    }
    (out, dw, dh)
}

/// A text box in detector-map pixels (`x1`/`y1` exclusive).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DetBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub score: f32,
}

/// DB postprocessing on a `w`×`h` probability map: threshold, 4-connected components, mean
/// probability, unclip, clamp. Boxes are ordered top to bottom, left to right.
pub(crate) fn db_postprocess(prob: &[f32], w: usize, h: usize) -> Vec<DetBox> {
    let mut seen = vec![false; w * h];
    let mut boxes = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if seen[start] || prob[start] <= DB_THRESHOLD {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        let (mut sum, mut count) = (0.0f64, 0usize);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            sum += prob[i] as f64;
            count += 1;
            let mut visit = |j: usize| {
                if !seen[j] && prob[j] > DB_THRESHOLD {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < h {
                visit(i + w);
            }
        }
        let (bw, bh) = (x1 + 1 - x0, y1 + 1 - y0);
        if bw.min(bh) < DB_MIN_SIDE {
            continue;
        }
        let score = (sum / count as f64) as f32;
        if score < DB_BOX_THRESHOLD {
            continue;
        }
        let (fw, fh) = (bw as f32, bh as f32);
        let d = fw * fh * DB_UNCLIP_RATIO / (2.0 * (fw + fh));
        boxes.push(DetBox {
            x0: (x0 as f32 - d).max(0.0),
            y0: (y0 as f32 - d).max(0.0),
            x1: (x1 as f32 + 1.0 + d).min(w as f32),
            y1: (y1 as f32 + 1.0 + d).min(h as f32),
            score,
        });
    }
    boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    boxes
}

/// Recogniser input for one crop: height `height`, width ≤ `max_width` keeping the aspect
/// ratio, right-padded with zeros to `max_width`, BGR, `(x/255 − 0.5)/0.5`, NCHW. Returns the
/// data and the padded width.
pub(crate) fn rec_preprocess(crop: &RgbaImage, height: usize, max_width: usize) -> (Vec<f32>, usize) {
    let (cw, ch) = crop.dimensions();
    let ratio = cw as f32 / ch.max(1) as f32;
    let rw = ((height as f32 * ratio).ceil() as usize).clamp(1, max_width);
    let resized = image::imageops::resize(crop, rw as u32, height as u32, image::imageops::FilterType::Triangle);
    let plane = height * max_width;
    let mut out = vec![0.0f32; 3 * plane];
    for (x, y, p) in resized.enumerate_pixels() {
        let i = y as usize * max_width + x as usize;
        let bgr = [p[2], p[1], p[0]];
        for c in 0..3 {
            out[c * plane + i] = (bgr[c] as f32 / 255.0 - 0.5) / 0.5;
        }
    }
    (out, max_width)
}

/// The dictionary file: one character per line.
pub(crate) fn parse_dictionary(text: &str) -> Vec<String> {
    text.lines().map(|l| l.trim_end_matches('\r').to_string()).collect()
}

/// CTC greedy decoding of `timesteps`×`classes` scores (probabilities, or logits that get a
/// softmax). Returns the text and the mean probability of the kept characters.
pub(crate) fn ctc_decode(scores: &[f32], timesteps: usize, classes: usize, dict: &[String]) -> Option<(String, f32)> {
    if classes == 0 || scores.len() < timesteps * classes {
        return None;
    }
    let mut text = String::new();
    let mut probs = Vec::new();
    let mut previous = 0usize;
    for t in 0..timesteps {
        let row = &scores[t * classes..(t + 1) * classes];
        let is_prob = row.iter().all(|v| (0.0..=1.0).contains(v)) && (row.iter().sum::<f32>() - 1.0).abs() < 0.05;
        let (best, best_p) = if is_prob {
            argmax(row)
        } else {
            let max = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let sum: f32 = row.iter().map(|v| (v - max).exp()).sum();
            let (i, v) = argmax(row);
            (i, (v - max).exp() / sum)
        };
        if best != 0 && best != previous {
            text.push_str(dict.get(best - 1).map_or(" ", String::as_str));
            probs.push(best_p);
        }
        previous = best;
    }
    let text = text.trim().to_string();
    if text.is_empty() {
        return None;
    }
    Some((text, probs.iter().sum::<f32>() / probs.len() as f32))
}

fn argmax(row: &[f32]) -> (usize, f32) {
    row.iter().copied().enumerate().fold((0, f32::NEG_INFINITY), |best, (i, v)| if v > best.1 { (i, v) } else { best })
}

/// Paddle's raw confidence on Vision's scale.
pub(crate) fn calibrate(raw: f32) -> f32 {
    ((raw - CAL_OFFSET) / CAL_SCALE).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn detector_sizes_are_multiples_of_32_within_the_limit() {
        assert_eq!(det_input_size(4096, 2731, 2048), (2048, 1376));
        assert_eq!(det_input_size(640, 480, 2048), (640, 480));
        assert_eq!(det_input_size(100, 10, 2048), (96, 32));
        let (w, h) = det_input_size(3000, 2000, 1536);
        assert!(w <= 1536 && w % 32 == 0 && h % 32 == 0);
    }

    #[test]
    fn detector_input_is_bgr_nchw_with_imagenet_values() {
        let img = RgbaImage::from_pixel(32, 32, Rgba([255, 0, 0, 255]));
        let (data, w, h) = det_preprocess(&img, 2048);
        assert_eq!((w, h), (32, 32));
        let plane = w * h;
        // Red lands in the third (R) plane of BGR.
        assert!((data[0] - (0.0 - 0.485) / 0.229).abs() < 1e-5);
        assert!((data[2 * plane] - (1.0 - 0.406) / 0.225).abs() < 1e-5);
    }

    #[test]
    fn db_postprocess_finds_and_unclips_text_regions() {
        let (w, h) = (64, 32);
        let mut prob = vec![0.0f32; w * h];
        // A 10×6 block of confident text, a faint blob below the box threshold, and a sliver.
        for y in 10..16 {
            for x in 20..30 {
                prob[y * w + x] = 0.9;
            }
        }
        for y in 2..8 {
            for x in 2..8 {
                prob[y * w + x] = 0.4;
            }
        }
        for x in 40..60 {
            prob[20 * w + x] = 0.95;
        }
        let boxes = db_postprocess(&prob, w, h);
        assert_eq!(boxes.len(), 1);
        let b = boxes[0];
        let d = 10.0 * 6.0 * 1.5 / 32.0;
        assert!((b.x0 - (20.0 - d)).abs() < 1e-4 && (b.y0 - (10.0 - d)).abs() < 1e-4);
        assert!((b.x1 - (30.0 + d)).abs() < 1e-4 && (b.y1 - (16.0 + d)).abs() < 1e-4);
        assert!((b.score - 0.9).abs() < 1e-5);
    }

    #[test]
    fn db_boxes_are_clamped_to_the_map() {
        let (w, h) = (16, 16);
        let prob = vec![0.8f32; w * h];
        let boxes = db_postprocess(&prob, w, h);
        assert_eq!(boxes, vec![DetBox { x0: 0.0, y0: 0.0, x1: 16.0, y1: 16.0, score: 0.8 }]);
    }

    #[test]
    fn recogniser_input_keeps_the_aspect_ratio_and_pads_with_zeros() {
        let crop = RgbaImage::from_pixel(20, 40, Rgba([255, 255, 255, 255]));
        let (data, width) = rec_preprocess(&crop, 48, 320);
        assert_eq!(width, 320);
        assert_eq!(data.len(), 3 * 48 * 320);
        // 20×40 → 24×48: white inside, zero padding after.
        assert!((data[23] - 1.0).abs() < 1e-5);
        assert_eq!(data[24], 0.0);
        let wide = RgbaImage::from_pixel(400, 10, Rgba([0, 0, 0, 255]));
        let (data, _) = rec_preprocess(&wide, 48, 320);
        assert!((data[319] + 1.0).abs() < 1e-5);
    }

    fn one_hot(rows: &[usize], classes: usize, p: f32) -> Vec<f32> {
        let rest = (1.0 - p) / (classes - 1) as f32;
        rows.iter().flat_map(|&r| (0..classes).map(move |c| if c == r { p } else { rest })).collect()
    }

    #[test]
    fn ctc_collapses_repeats_and_drops_blanks() {
        let dict: Vec<String> = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"].iter().map(|s| s.to_string()).collect();
        let classes = dict.len() + 2;
        // "1", "1", blank, "1", "0", "0" → "110"; past the dictionary is a space.
        let scores = one_hot(&[2, 2, 0, 2, 1, 1], classes, 0.9);
        let (text, raw) = ctc_decode(&scores, 6, classes, &dict).unwrap();
        assert_eq!(text, "110");
        assert!((raw - 0.9).abs() < 1e-5);
        let scores = one_hot(&[8, 11, 10], classes, 0.8);
        assert_eq!(ctc_decode(&scores, 3, classes, &dict).unwrap().0, "7 9");
        assert!(ctc_decode(&one_hot(&[0, 0], classes, 0.9), 2, classes, &dict).is_none());
    }

    #[test]
    fn ctc_takes_logits_too() {
        let dict: Vec<String> = vec!["4".into(), "2".into()];
        let classes = 4;
        let scores = vec![0.0, 5.0, 0.0, 0.0, 0.0, 0.0, 5.0, 0.0];
        let (text, raw) = ctc_decode(&scores, 2, classes, &dict).unwrap();
        assert_eq!(text, "42");
        let expected = 5f32.exp() / (5f32.exp() + 3.0);
        assert!((raw - expected).abs() < 1e-5);
    }

    #[test]
    fn calibration_maps_onto_visions_thresholds() {
        assert!((calibrate(0.725) - 0.5).abs() < 1e-5);
        assert!((calibrate(0.8375) - 0.75).abs() < 1e-5);
        assert_eq!(calibrate(0.3), 0.0);
        assert_eq!(calibrate(1.0), 1.0);
    }

    #[test]
    fn artifacts_are_pinned_and_sized() {
        assert_eq!(total_bytes(), 4_745_517 + 7_830_888 + 1_416);
        for a in &JERSEY_OCR_ARTIFACTS {
            assert_eq!(a.sha256.len(), 64);
            assert!(a.download_url.starts_with("https://huggingface.co/") && a.download_url.contains("/resolve/"));
        }
    }

    /// Needs the models (Settings › Transcription & Tools › Download; they go to the app's
    /// models folder): `cargo test paddle_reads -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn paddle_reads_a_generated_number() {
        if !is_installed() {
            eprintln!("PaddleOCR models not installed; skipping");
            return;
        }
        let mut img = RgbaImage::from_pixel(640, 480, Rgba([255, 255, 255, 255]));
        crate::jersey_ocr::test_support::draw_number(&mut img, "23", 200, 120, 20, Rgba([0, 0, 0, 255]));
        let img = image::imageops::blur(&img, 4.0);
        let found = PaddleRecognizer.recognize(&img).expect("PaddleOCR runs");
        eprintln!("{found:?}");
        let hit = found.iter().find(|o| o.text.trim() == "23").unwrap_or_else(|| panic!("expected 23, got {found:?}"));
        let b = hit.bounding_box;
        assert!(b.mid_x() > 0.3 && b.mid_x() < 0.7, "{b:?}");
        assert!(b.mid_y() > 0.45 && b.mid_y() < 0.8, "{b:?}");
        assert!(hit.confidence > 0.5, "{hit:?}");
    }

    #[test]
    fn dictionary_lines_keep_their_characters() {
        assert_eq!(parse_dictionary("0\r\n1\n \nA"), vec!["0", "1", " ", "A"]);
    }
}
