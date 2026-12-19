use crate::ingest::sha256_file;
use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use image::{DynamicImage, RgbImage};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::TensorRef;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Pinned Apache-2.0 upstream HuggingFace revision from `fal/AuraFace-v1` (identical to
/// upstream SwiftUI Aagedal Photo Agent 3.0 `bundled-components.json`).
#[allow(dead_code)]
pub const AURAFACE_HF_REVISION: &str = "af6d057c9b0ec4071d4c49c80e3539258798b609";

/// Canonical ArcFace / AuraFace 5-point landmark template in 112×112 top-left coordinates.
pub const ARCFACE_TEMPLATE_5PT: [(f32, f32); 5] = [
    (38.2946, 51.6963), // image-left eye
    (73.5318, 51.5014), // image-right eye
    (56.0252, 71.7366), // nose tip
    (41.5493, 92.3655), // left mouth corner
    (70.7299, 92.2041), // right mouth corner
];

/// Embedding-space version matching upstream SwiftUI `FaceRecognitionDefaults.embeddingVersion`.
/// - `1`: legacy 64-dim spatial appearance descriptor
/// - `3`: AuraFace-v1 (`glintr100.onnx`) 512-dim L2-normalized ArcFace embedding
pub const EMBEDDING_VERSION_LEGACY: u32 = 1;
pub const EMBEDDING_VERSION_AURAFACE_V1: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceModelKind {
    /// SCRFD-10G face detector + 5-point facial landmarks (~16.9 MB, Apache-2.0).
    Scrfd10gDetector,
    /// AuraFace-v1 (`glintr100.onnx`) 512-dim ArcFace face embedder (~260.7 MB, Apache-2.0).
    AuraFaceRecognizer,
}

#[derive(Debug, Clone, Copy)]
pub struct FaceModelSpec {
    pub kind: FaceModelKind,
    pub display_name: &'static str,
    pub filename: &'static str,
    pub download_url: &'static str,
    pub sha256: &'static str,
    pub approx_mb: u32,
}

pub const SCRFD_10G_SPEC: FaceModelSpec = FaceModelSpec {
    kind: FaceModelKind::Scrfd10gDetector,
    display_name: "SCRFD-10G Face Detector (5-pt Landmarks)",
    filename: "scrfd_10g_bnkps.onnx",
    download_url: "https://huggingface.co/fal/AuraFace-v1/resolve/af6d057c9b0ec4071d4c49c80e3539258798b609/scrfd_10g_bnkps.onnx",
    sha256: "5838f7fe053675b1c7a08b633df49e7af5495cee0493c7dcf6697200b85b5b91",
    approx_mb: 17,
};

pub const AURAFACE_SPEC: FaceModelSpec = FaceModelSpec {
    kind: FaceModelKind::AuraFaceRecognizer,
    display_name: "AuraFace-v1 Face Recognition (512-d ArcFace)",
    filename: "glintr100.onnx",
    download_url: "https://huggingface.co/fal/AuraFace-v1/resolve/af6d057c9b0ec4071d4c49c80e3539258798b609/glintr100.onnx",
    sha256: "a7933ea5330113b01c9b60351d8f4c33003f145d8470ac5f0e52ee2effe25c60",
    approx_mb: 261,
};

/// 5-point facial landmarks in normalized `[0.0..=1.0]` top-left image coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FaceLandmarks {
    /// Image-left eye `(x, y)`
    pub left_eye: (f32, f32),
    /// Image-right eye `(x, y)`
    pub right_eye: (f32, f32),
    /// Optional nose tip & mouth corners (populated by SCRFD-10G; `None` when only 2 eyes available).
    pub nose: Option<(f32, f32)>,
    pub left_mouth: Option<(f32, f32)>,
    pub right_mouth: Option<(f32, f32)>,
}

/// Raw face detection returned by SCRFD-10G / Vision before embedding extraction.
#[derive(Debug, Clone, Copy)]
pub struct RawFaceDetection {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub confidence: f32,
    pub landmarks: Option<FaceLandmarks>,
}

/// Directory storing on-demand verified ONNX face models.
pub fn models_dir() -> PathBuf {
    app_config_dir().join("models")
}

pub fn model_path(spec: &FaceModelSpec) -> PathBuf {
    models_dir().join(spec.filename)
}

pub fn is_model_installed(spec: &FaceModelSpec) -> bool {
    let p = model_path(spec);
    std::fs::metadata(&p)
        .map(|m| m.is_file() && m.len() > 100_000)
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeuralFaceStatus {
    pub scrfd_installed: bool,
    pub auraface_installed: bool,
}

impl NeuralFaceStatus {
    pub fn probe() -> Self {
        Self {
            scrfd_installed: is_model_installed(&SCRFD_10G_SPEC),
            auraface_installed: is_model_installed(&AURAFACE_SPEC),
        }
    }

    pub fn detector_label(self) -> &'static str {
        if self.scrfd_installed {
            "SCRFD-10G (ONNX Neural + 5-pt Landmarks)"
        } else {
            #[cfg(target_os = "macos")]
            {
                "Apple Vision (Native)"
            }
            #[cfg(not(target_os = "macos"))]
            {
                "Heuristic Fallback (Download SCRFD-10G for neural accuracy)"
            }
        }
    }

    pub fn recognizer_label(self) -> &'static str {
        if self.auraface_installed {
            "AuraFace-v1 (512-d ArcFace ONNX)"
        } else {
            "Legacy 64-d Appearance (Download AuraFace-v1 for identity matching)"
        }
    }
}

/// Format a 32-byte SHA-256 digest as lowercase hex.
pub fn sha256_hex(bytes: &[u8; 32]) -> String {
    let mut s = String::with_capacity(64);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Verify an ONNX model file against its manifest-pinned SHA-256 digest.
pub fn verify_model_sha256(path: &Path, expected_hex: &str) -> Result<()> {
    let actual = sha256_file(path)
        .with_context(|| format!("compute SHA-256 of {}", path.display()))?;
    let actual_hex = sha256_hex(&actual);
    if !actual_hex.eq_ignore_ascii_case(expected_hex) {
        return Err(anyhow!(
            "SHA-256 verification failed for {}: expected {}, got {}",
            path.display(),
            expected_hex,
            actual_hex
        ));
    }
    Ok(())
}

/// Download a pinned Apache-2.0 ONNX model into a sibling temp file, verify its SHA-256 digest,
/// and atomically rename into `models_dir()`. Cancellable via `cancel`.
pub fn download_and_verify_model(spec: &FaceModelSpec, cancel: &AtomicBool) -> Result<PathBuf> {
    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("Model download cancelled"));
    }
    let dir = models_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("create models directory {}", dir.display()))?;
    let final_path = dir.join(spec.filename);

    // If already installed and hash-verified, skip download
    if final_path.is_file() && verify_model_sha256(&final_path, spec.sha256).is_ok() {
        reload_cached_session(spec.kind);
        return Ok(final_path);
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = dir.join(format!(
        ".{}.download_{}_{nanos}.tmp",
        spec.filename,
        std::process::id()
    ));

    let mut cmd = Command::new("curl");
    cmd.arg("--location")
        .arg("--fail")
        .arg("--silent")
        .arg("--show-error")
        .arg("--connect-timeout")
        .arg("20")
        .arg("--max-time")
        .arg("900")
        .arg("-o")
        .arg(&tmp_path)
        .arg(spec.download_url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().with_context(|| "failed to invoke `curl`")?;
    let output = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&tmp_path);
            return Err(anyhow!("Model download cancelled"));
        }
        match child.try_wait() {
            Ok(Some(_)) => break child.wait_with_output().with_context(|| "wait for `curl`")?,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(80)),
            Err(err) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err).with_context(|| "poll `curl`");
            }
        }
    };

    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(anyhow!(
            "Failed to download {}: {}",
            spec.filename,
            if stderr.is_empty() {
                format!("curl exit {}", output.status)
            } else {
                stderr
            }
        ));
    }

    if let Err(err) = verify_model_sha256(&tmp_path, spec.sha256) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    std::fs::rename(&tmp_path, &final_path).with_context(|| {
        format!(
            "install verified model {} -> {}",
            tmp_path.display(),
            final_path.display()
        )
    })?;

    reload_cached_session(spec.kind);
    Ok(final_path)
}

/// Remove a downloaded ONNX model from disk and unload its cached ORT session.
pub fn remove_installed_model(spec: &FaceModelSpec) -> Result<()> {
    let p = model_path(spec);
    if p.exists() {
        std::fs::remove_file(&p)?;
    }
    clear_cached_session(spec.kind);
    Ok(())
}

// -----------------------------------------------------------------------------
// Lazy, reloadable ONNX Runtime Session Registry
// -----------------------------------------------------------------------------

type SharedSession = Arc<Mutex<Session>>;

fn scrfd_session_slot() -> &'static RwLock<Option<SharedSession>> {
    static SLOT: OnceLock<RwLock<Option<SharedSession>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

fn auraface_session_slot() -> &'static RwLock<Option<SharedSession>> {
    static SLOT: OnceLock<RwLock<Option<SharedSession>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

fn clear_cached_session(kind: FaceModelKind) {
    let slot = match kind {
        FaceModelKind::Scrfd10gDetector => scrfd_session_slot(),
        FaceModelKind::AuraFaceRecognizer => auraface_session_slot(),
    };
    if let Ok(mut guard) = slot.write() {
        *guard = None;
    }
}

fn reload_cached_session(kind: FaceModelKind) {
    clear_cached_session(kind);
    let _ = get_or_load_session(kind);
}

fn ort_environment() -> Result<&'static Environment> {
    static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();
    let res = ENV.get_or_init(|| {
        ort::init()
            .with_name("aagedal-photo-agent")
            .build()
            .map_err(|e| format!("ORT environment init: {e}"))
    });
    match res {
        Ok(env) => Ok(env),
        Err(msg) => Err(anyhow!("{msg}")),
    }
}

fn build_ort_session(path: &Path) -> Result<Session> {
    let env = ort_environment()?;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 4))
        .unwrap_or(2);
    let mut builder = Session::builder(env)
        .map_err(|e| anyhow!("ORT session builder: {e}"))?
        .with_intra_threads(threads)
        .map_err(|e| anyhow!("ORT intra_threads: {e}"))?;

    #[cfg(target_os = "macos")]
    {
        builder = builder
            .with_execution_providers([ort::ep::CoreML::default().build()])
            .map_err(|e| anyhow!("ORT CoreML EP: {e}"))?;
    }

    builder
        .commit_from_file(path)
        .map_err(|e| anyhow!("load ONNX model {}: {e}", path.display()))
}

fn get_or_load_session(kind: FaceModelKind) -> Option<SharedSession> {
    let (spec, slot) = match kind {
        FaceModelKind::Scrfd10gDetector => (&SCRFD_10G_SPEC, scrfd_session_slot()),
        FaceModelKind::AuraFaceRecognizer => (&AURAFACE_SPEC, auraface_session_slot()),
    };

    if let Ok(guard) = slot.read()
        && let Some(ref s) = *guard
    {
        return Some(Arc::clone(s));
    }

    let path = model_path(spec);
    if !path.is_file() {
        return None;
    }

    let mut guard = slot.write().ok()?;
    if let Some(ref s) = *guard {
        return Some(Arc::clone(s));
    }

    match build_ort_session(&path) {
        Ok(session) => {
            let shared = Arc::new(Mutex::new(session));
            *guard = Some(Arc::clone(&shared));
            Some(shared)
        }
        Err(err) => {
            eprintln!("[apa-faces] Failed to initialize ORT session for {}: {err}", spec.filename);
            None
        }
    }
}

// -----------------------------------------------------------------------------
// SCRFD-10G Face Detection + 5-Point Landmarks (with Optional 3×2 Tiled Pass)
// -----------------------------------------------------------------------------

const SCRFD_INPUT_SIZE: usize = 640;

/// Run SCRFD-10G neural face detection on `img` if the model is installed.
/// Returns `Some(detections)` when SCRFD ran (including empty vec if no faces), or `None` if
/// SCRFD is not installed or failed to run.
pub fn detect_faces_scrfd(
    img: &DynamicImage,
    min_confidence: f32,
    tiled: bool,
) -> Option<Vec<RawFaceDetection>> {
    let session = get_or_load_session(FaceModelKind::Scrfd10gDetector)?;
    let rgb = img.to_rgb8();
    let (iw, ih) = rgb.dimensions();
    if iw < 16 || ih < 16 {
        return Some(Vec::new());
    }

    // Whole-image pass first (best-centered detections win NMS ties)
    let mut merged = run_scrfd_on_rgb(&session, &rgb, min_confidence).ok()?;

    if tiled && iw.max(ih) >= 1000 {
        for (tx0, ty0, tw, th) in tile_regions_3x2() {
            let px0 = (tx0 * iw as f32).floor() as u32;
            let py0 = (ty0 * ih as f32).floor() as u32;
            let pw = ((tw * iw as f32).ceil() as u32).clamp(32, iw - px0);
            let ph = ((th * ih as f32).ceil() as u32).clamp(32, ih - py0);
            let tile = image::imageops::crop_imm(&rgb, px0, py0, pw, ph).to_image();
            if let Ok(tile_dets) = run_scrfd_on_rgb(&session, &tile, min_confidence) {
                for d in tile_dets {
                    // Map tile-normalized coords back to full-image normalized coords
                    let fx = (px0 as f32 + d.x * pw as f32) / iw as f32;
                    let fy = (py0 as f32 + d.y * ph as f32) / ih as f32;
                    let fw = (d.w * pw as f32) / iw as f32;
                    let fh = (d.h * ph as f32) / ih as f32;
                    let mapped_lm = d.landmarks.map(|lm| {
                        let map_pt = |(lx, ly): (f32, f32)| {
                            (
                                (px0 as f32 + lx * pw as f32) / iw as f32,
                                (py0 as f32 + ly * ph as f32) / ih as f32,
                            )
                        };
                        FaceLandmarks {
                            left_eye: map_pt(lm.left_eye),
                            right_eye: map_pt(lm.right_eye),
                            nose: lm.nose.map(map_pt),
                            left_mouth: lm.left_mouth.map(map_pt),
                            right_mouth: lm.right_mouth.map(map_pt),
                        }
                    });
                    let mapped = RawFaceDetection {
                        x: fx.clamp(0.0, 0.98),
                        y: fy.clamp(0.0, 0.98),
                        w: fw.clamp(0.01, 1.0 - fx.clamp(0.0, 0.98)),
                        h: fh.clamp(0.01, 1.0 - fy.clamp(0.0, 0.98)),
                        confidence: d.confidence,
                        landmarks: mapped_lm,
                    };
                    if !merged.iter().any(|existing| raw_iou(*existing, mapped) >= 0.45) {
                        merged.push(mapped);
                    }
                }
            }
        }
    }

    Some(nms_raw_detections(merged, 0.42))
}

/// Overlapping 3×2 tile grid matching upstream SwiftUI `FaceDetectionService.tileRegions()`.
pub fn tile_regions_3x2() -> Vec<(f32, f32, f32, f32)> {
    const COLS: usize = 3;
    const ROWS: usize = 2;
    const OVERLAP: f32 = 0.15;
    let mut tiles = Vec::with_capacity(COLS * ROWS);
    for r in 0..ROWS {
        for c in 0..COLS {
            let x0 = (c as f32 / COLS as f32 - OVERLAP).max(0.0);
            let x1 = ((c + 1) as f32 / COLS as f32 + OVERLAP).min(1.0);
            let y0 = (r as f32 / ROWS as f32 - OVERLAP).max(0.0);
            let y1 = ((r + 1) as f32 / ROWS as f32 + OVERLAP).min(1.0);
            tiles.push((x0, y0, x1 - x0, y1 - y0));
        }
    }
    tiles
}

fn run_scrfd_on_rgb(
    session: &SharedSession,
    rgb: &RgbImage,
    min_confidence: f32,
) -> Result<Vec<RawFaceDetection>> {
    let (iw, ih) = rgb.dimensions();
    let (input_buf, det_scale) = prepare_scrfd_input(rgb, SCRFD_INPUT_SIZE);
    let tensor = TensorRef::from_array_view((
        [1usize, 3, SCRFD_INPUT_SIZE, SCRFD_INPUT_SIZE],
        input_buf.as_slice(),
    ))
    .map_err(|e| anyhow!("SCRFD input tensor: {e}"))?;

    let mut guard = session
        .lock()
        .map_err(|_| anyhow!("SCRFD session mutex poisoned"))?;
    let outputs = guard
        .run(ort::inputs![tensor])
        .map_err(|e| anyhow!("SCRFD inference failed: {e}"))?;

    // Collect outputs grouped by (anchor_count, feature_dim)
    let mut stride_scores: [Option<Vec<f32>>; 3] = [None, None, None];
    let mut stride_bboxes: [Option<Vec<f32>>; 3] = [None, None, None];
    let mut stride_kps: [Option<Vec<f32>>; 3] = [None, None, None];

    let strides: [usize; 3] = [8, 16, 32];
    let expected_anchors: [usize; 3] = [
        (SCRFD_INPUT_SIZE / 8) * (SCRFD_INPUT_SIZE / 8) * 2,
        (SCRFD_INPUT_SIZE / 16) * (SCRFD_INPUT_SIZE / 16) * 2,
        (SCRFD_INPUT_SIZE / 32) * (SCRFD_INPUT_SIZE / 32) * 2,
    ];

    for i in 0..outputs.len() {
        let Ok((shape, slice)) = outputs[i].try_extract_tensor::<f32>() else {
            continue;
        };
        let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
        let total = slice.len();
        let last_dim = *dims.last().unwrap_or(&1);
        let anchor_cnt = total / last_dim.max(1);

        if let Some(s_idx) = expected_anchors.iter().position(|&a| a == anchor_cnt) {
            match last_dim {
                1 => stride_scores[s_idx] = Some(slice.to_vec()),
                4 => stride_bboxes[s_idx] = Some(slice.to_vec()),
                10 => stride_kps[s_idx] = Some(slice.to_vec()),
                _ => {}
            }
        }
    }

    let matched_strides = (0..3)
        .filter(|&s| stride_scores[s].is_some() && stride_bboxes[s].is_some())
        .count();
    if matched_strides == 0 {
        return Err(anyhow!(
            "SCRFD output tensor shapes did not match expected 640x640 FPN strides (got {} outputs)",
            outputs.len()
        ));
    }

    let mut dets = Vec::new();
    for s_idx in 0..3 {
        let (Some(scores), Some(bboxes)) = (&stride_scores[s_idx], &stride_bboxes[s_idx]) else {
            continue;
        };
        let kps_opt = stride_kps[s_idx].as_deref();
        let decoded = decode_scrfd_stride(
            strides[s_idx],
            SCRFD_INPUT_SIZE,
            det_scale,
            iw as f32,
            ih as f32,
            scores,
            bboxes,
            kps_opt,
            min_confidence,
        );
        dets.extend(decoded);
    }

    Ok(nms_raw_detections(dets, 0.40))
}

/// Letterbox `rgb` into top-left of `input_size × input_size` NCHW RGB `(px - 127.5) / 128.0`.
pub fn prepare_scrfd_input(rgb: &RgbImage, input_size: usize) -> (Vec<f32>, f32) {
    let (iw, ih) = rgb.dimensions();
    let scale = (input_size as f32 / iw as f32).min(input_size as f32 / ih as f32);
    let new_w = ((iw as f32 * scale).round() as u32).clamp(1, input_size as u32);
    let new_h = ((ih as f32 * scale).round() as u32).clamp(1, input_size as u32);
    let resized = image::imageops::resize(
        rgb,
        new_w,
        new_h,
        image::imageops::FilterType::Triangle,
    );

    let plane = input_size * input_size;
    // Zero-padded region corresponds to pixel=0 -> -127.5/128.0
    let mut out = vec![-127.5 / 128.0f32; 3 * plane];
    let raw = resized.as_raw();
    let rw = new_w as usize;
    let rh = new_h as usize;

    for y in 0..rh {
        let dst_row = y * input_size;
        let src_row = y * rw * 3;
        for x in 0..rw {
            let so = src_row + x * 3;
            let idx = dst_row + x;
            out[idx] = (raw[so] as f32 - 127.5) / 128.0;
            out[plane + idx] = (raw[so + 1] as f32 - 127.5) / 128.0;
            out[2 * plane + idx] = (raw[so + 2] as f32 - 127.5) / 128.0;
        }
    }
    (out, scale)
}

/// Decode one SCRFD FPN stride (`8`, `16`, or `32`) into normalized image-space detections.
#[allow(clippy::too_many_arguments)]
pub fn decode_scrfd_stride(
    stride: usize,
    input_size: usize,
    det_scale: f32,
    img_w: f32,
    img_h: f32,
    scores: &[f32],
    bboxes: &[f32],
    kps: Option<&[f32]>,
    min_confidence: f32,
) -> Vec<RawFaceDetection> {
    let grid = input_size / stride;
    let num_anchors = 2usize;
    let s_f32 = stride as f32;
    let inv_scale = 1.0 / det_scale.max(1e-6);
    let mut out = Vec::new();

    for gy in 0..grid {
        let cy = gy as f32 * s_f32;
        for gx in 0..grid {
            let cx = gx as f32 * s_f32;
            for a in 0..num_anchors {
                let idx = (gy * grid + gx) * num_anchors + a;
                if idx >= scores.len() || idx * 4 + 3 >= bboxes.len() {
                    continue;
                }
                let conf = scores[idx];
                if !conf.is_finite() || conf < min_confidence {
                    continue;
                }

                // distance2bbox
                let x1_in = cx - bboxes[idx * 4] * s_f32;
                let y1_in = cy - bboxes[idx * 4 + 1] * s_f32;
                let x2_in = cx + bboxes[idx * 4 + 2] * s_f32;
                let y2_in = cy + bboxes[idx * 4 + 3] * s_f32;

                let x1 = (x1_in * inv_scale / img_w).clamp(0.0, 1.0);
                let y1 = (y1_in * inv_scale / img_h).clamp(0.0, 1.0);
                let x2 = (x2_in * inv_scale / img_w).clamp(0.0, 1.0);
                let y2 = (y2_in * inv_scale / img_h).clamp(0.0, 1.0);
                let bw = x2 - x1;
                let bh = y2 - y1;
                if bw < 0.012 || bh < 0.012 {
                    continue;
                }

                // Slight portrait padding matching Vision & SwiftUI thumbnail framing
                let pad_x = bw * 0.10;
                let pad_top = bh * 0.14;
                let pad_bot = bh * 0.08;
                let px0 = (x1 - pad_x).clamp(0.0, 0.96);
                let py0 = (y1 - pad_top).clamp(0.0, 0.96);
                let px1 = (x2 + pad_x).clamp(px0 + 0.015, 1.0);
                let py1 = (y2 + pad_bot).clamp(py0 + 0.015, 1.0);

                // distance2kps (5 points: left_eye, right_eye, nose, left_mouth, right_mouth)
                let landmarks = kps.and_then(|kp| {
                    if idx * 10 + 9 >= kp.len() {
                        return None;
                    }
                    let pt = |k: usize| -> (f32, f32) {
                        let kx = (cx + kp[idx * 10 + k * 2] * s_f32) * inv_scale / img_w;
                        let ky = (cy + kp[idx * 10 + k * 2 + 1] * s_f32) * inv_scale / img_h;
                        (kx.clamp(0.0, 1.0), ky.clamp(0.0, 1.0))
                    };
                    let mut le = pt(0);
                    let mut re = pt(1);
                    if le.0 > re.0 {
                        std::mem::swap(&mut le, &mut re);
                    }
                    Some(FaceLandmarks {
                        left_eye: le,
                        right_eye: re,
                        nose: Some(pt(2)),
                        left_mouth: Some(pt(3)),
                        right_mouth: Some(pt(4)),
                    })
                });

                out.push(RawFaceDetection {
                    x: px0,
                    y: py0,
                    w: px1 - px0,
                    h: py1 - py0,
                    confidence: conf.clamp(0.0, 0.999),
                    landmarks,
                });
            }
        }
    }
    out
}

pub fn raw_iou(a: RawFaceDetection, b: RawFaceDetection) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    let inter = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    if inter <= 0.0 {
        return 0.0;
    }
    let union = (a.w * a.h + b.w * b.h - inter).max(1e-6);
    inter / union
}

pub fn nms_raw_detections(
    mut dets: Vec<RawFaceDetection>,
    iou_thresh: f32,
) -> Vec<RawFaceDetection> {
    dets.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept = Vec::with_capacity(dets.len());
    for cand in dets {
        if kept.iter().all(|k| raw_iou(*k, cand) <= iou_thresh) {
            kept.push(cand);
        }
    }
    kept
}

// -----------------------------------------------------------------------------
// Canonical 112×112 ArcFace Alignment + AuraFace-v1 512-d Identity Embedding
// -----------------------------------------------------------------------------

/// Solve 2D similarity transform `dst = [a, -b; b, a] * src + [tx, ty]` via closed-form least
/// squares (Umeyama 2D similarity) mapping `src_pts` onto `dst_pts`.
/// Works cleanly for both 2-point (eyes only) and 5-point (full InsightFace landmarks) inputs.
pub fn estimate_similarity_2d(
    src_pts: &[(f32, f32)],
    dst_pts: &[(f32, f32)],
) -> Option<(f32, f32, f32, f32)> {
    let n = src_pts.len().min(dst_pts.len());
    if n < 2 {
        return None;
    }
    let nf = n as f32;
    let (mut sx_m, mut sy_m, mut dx_m, mut dy_m) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for i in 0..n {
        sx_m += src_pts[i].0;
        sy_m += src_pts[i].1;
        dx_m += dst_pts[i].0;
        dy_m += dst_pts[i].1;
    }
    sx_m /= nf;
    sy_m /= nf;
    dx_m /= nf;
    dy_m /= nf;

    let mut var_src = 0.0f32;
    let mut num_a = 0.0f32;
    let mut num_b = 0.0f32;
    for i in 0..n {
        let xs = src_pts[i].0 - sx_m;
        let ys = src_pts[i].1 - sy_m;
        let xd = dst_pts[i].0 - dx_m;
        let yd = dst_pts[i].1 - dy_m;
        var_src += xs * xs + ys * ys;
        num_a += xs * xd + ys * yd;
        num_b += xs * yd - ys * xd;
    }
    if var_src < 1e-6 {
        return None;
    }
    let a = num_a / var_src;
    let b = num_b / var_src;
    let tx = dx_m - (a * sx_m - b * sy_m);
    let ty = dy_m - (b * sx_m + a * sy_m);
    Some((a, b, tx, ty))
}

/// Produce a canonical `112×112` upright RGB face crop aligned to the InsightFace/AuraFace
/// template using 5-point (or 2-eye) similarity transform with bilinear interpolation.
/// Falls back cleanly to a resized bounding-box crop if landmarks are absent.
pub fn align_face_112(
    rgb: &RgbImage,
    bbox: (f32, f32, f32, f32),
    landmarks: Option<FaceLandmarks>,
) -> RgbImage {
    let (iw, ih) = rgb.dimensions();
    if let Some(lm) = landmarks {
        let mut p0 = (lm.left_eye.0 * iw as f32, lm.left_eye.1 * ih as f32);
        let mut p1 = (lm.right_eye.0 * iw as f32, lm.right_eye.1 * ih as f32);
        if p0.0 > p1.0 {
            std::mem::swap(&mut p0, &mut p1);
        }
        let (src_pts, dst_pts): (Vec<(f32, f32)>, Vec<(f32, f32)>) =
            if let (Some(n), Some(ml), Some(mr)) = (lm.nose, lm.left_mouth, lm.right_mouth) {
                (
                    vec![
                        p0,
                        p1,
                        (n.0 * iw as f32, n.1 * ih as f32),
                        (ml.0 * iw as f32, ml.1 * ih as f32),
                        (mr.0 * iw as f32, mr.1 * ih as f32),
                    ],
                    ARCFACE_TEMPLATE_5PT.to_vec(),
                )
            } else {
                (
                    vec![p0, p1],
                    vec![ARCFACE_TEMPLATE_5PT[0], ARCFACE_TEMPLATE_5PT[1]],
                )
            };

        if let Some((a, b, tx, ty)) = estimate_similarity_2d(&src_pts, &dst_pts) {
            let det = a * a + b * b;
            if det > 1e-8 {
                let inv_det = 1.0 / det;
                let mut out = RgbImage::new(112, 112);
                let raw = rgb.as_raw();
                let w_us = iw as usize;
                let h_us = ih as usize;
                for dy in 0..112usize {
                    let y_rel = dy as f32 - ty;
                    for dx in 0..112usize {
                        let x_rel = dx as f32 - tx;
                        // Inverse of [a, -b; b, a] is [a, b; -b, a] / det
                        let sx = (a * x_rel + b * y_rel) * inv_det;
                        let sy = (-b * x_rel + a * y_rel) * inv_det;
                        let px = sample_bilinear_rgb(raw, w_us, h_us, sx, sy);
                        out.put_pixel(dx as u32, dy as u32, image::Rgb(px));
                    }
                }
                return out;
            }
        }
    }

    // Fallback: crop bounding box and resize cleanly to 112×112
    let x0 = (bbox.0 * iw as f32).round().clamp(0.0, (iw - 1) as f32) as u32;
    let y0 = (bbox.1 * ih as f32).round().clamp(0.0, (ih - 1) as f32) as u32;
    let cw = (bbox.2 * iw as f32).round().clamp(4.0, (iw - x0) as f32) as u32;
    let ch = (bbox.3 * ih as f32).round().clamp(4.0, (ih - y0) as f32) as u32;
    let sub = image::imageops::crop_imm(rgb, x0, y0, cw, ch).to_image();
    image::imageops::resize(&sub, 112, 112, image::imageops::FilterType::Triangle)
}

#[inline]
fn sample_bilinear_rgb(raw: &[u8], w: usize, h: usize, x: f32, y: f32) -> [u8; 3] {
    if x < 0.0 || y < 0.0 || x >= (w - 1) as f32 || y >= (h - 1) as f32 {
        let cx = x.round().clamp(0.0, (w - 1) as f32) as usize;
        let cy = y.round().clamp(0.0, (h - 1) as f32) as usize;
        let o = (cy * w + cx) * 3;
        return [raw[o], raw[o + 1], raw[o + 2]];
    }
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = x0 + 1;
    let y1 = y0 + 1;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let o00 = (y0 * w + x0) * 3;
    let o10 = (y0 * w + x1) * 3;
    let o01 = (y1 * w + x0) * 3;
    let o11 = (y1 * w + x1) * 3;

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    let mut out = [0u8; 3];
    for c in 0..3 {
        let v = raw[o00 + c] as f32 * w00
            + raw[o10 + c] as f32 * w10
            + raw[o01 + c] as f32 * w01
            + raw[o11 + c] as f32 * w11;
        out[c] = v.round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Pack an aligned `112×112` RGB face crop into AuraFace-v1's exact NCHW float32 tensor:
/// `[1, 3, 112, 112]`, RGB channel order, normalized `(pixel - 127.5) / 127.5`.
pub fn prepare_auraface_input(aligned_112: &RgbImage) -> Vec<f32> {
    let img = if aligned_112.dimensions() == (112, 112) {
        std::borrow::Cow::Borrowed(aligned_112)
    } else {
        std::borrow::Cow::Owned(image::imageops::resize(
            aligned_112,
            112,
            112,
            image::imageops::FilterType::Triangle,
        ))
    };
    let plane = 112 * 112;
    let mut out = vec![0.0f32; 3 * plane];
    let raw = img.as_raw();
    for idx in 0..plane {
        let so = idx * 3;
        out[idx] = (raw[so] as f32 - 127.5) / 127.5;
        out[plane + idx] = (raw[so + 1] as f32 - 127.5) / 127.5;
        out[2 * plane + idx] = (raw[so + 2] as f32 - 127.5) / 127.5;
    }
    out
}

/// Compute a 512-dim L2-normalized AuraFace-v1 identity embedding from a canonical 112×112 crop.
/// Returns `None` if `glintr100.onnx` is not installed or inference fails.
pub fn embed_face_auraface(aligned_112: &RgbImage) -> Option<Vec<f32>> {
    let session = get_or_load_session(FaceModelKind::AuraFaceRecognizer)?;
    let input_buf = prepare_auraface_input(aligned_112);
    let tensor = TensorRef::from_array_view(([1usize, 3, 112, 112], input_buf.as_slice())).ok()?;

    let mut guard = session.lock().ok()?;
    let outputs = guard.run(ort::inputs![tensor]).ok()?;
    let (_shape, slice) = outputs[0].try_extract_tensor::<f32>().ok()?;
    if slice.is_empty() {
        return None;
    }
    let mut vec = slice.to_vec();
    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-12 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    Some(vec)
}

/// Estimate face crop sharpness/capture quality (`0.0..=1.0`) via normalized Laplacian variance on
/// the aligned 112×112 face core. Used by two-pass quality-gated clustering & representative selection.
pub fn estimate_face_quality(aligned_112: &RgbImage, confidence: f32, pixel_size: f32) -> f32 {
    let (w, h) = aligned_112.dimensions();
    if w < 16 || h < 16 {
        return 0.1;
    }
    let raw = aligned_112.as_raw();
    let w_us = w as usize;
    let mut luma = vec![0.0f32; (w * h) as usize];
    for i in 0..luma.len() {
        let o = i * 3;
        luma[i] = (0.299 * raw[o] as f32 + 0.587 * raw[o + 1] as f32 + 0.114 * raw[o + 2] as f32)
            / 255.0;
    }

    // Laplacian energy inside central face region (excluding background margins)
    let x0 = w_us / 6;
    let x1 = (w_us * 5) / 6;
    let y0 = (h as usize) / 6;
    let y1 = (h as usize * 5) / 6;
    let mut sum_sq = 0.0f64;
    let mut n = 0.0f64;
    for y in y0..y1 {
        let row = y * w_us;
        for x in x0..x1 {
            let c = luma[row + x];
            let lap =
                4.0 * c - luma[row + x - 1] - luma[row + x + 1] - luma[row - w_us + x] - luma[row + w_us + x];
            sum_sq += (lap as f64) * (lap as f64);
            n += 1.0;
        }
    }
    let rms_lap = (sum_sq / n.max(1.0)).sqrt() as f32;
    let sharpness = (rms_lap * 10.5).clamp(0.0, 1.0);
    let size_score = ((pixel_size - 24.0) / 96.0).clamp(0.0, 1.0);
    (0.45 * sharpness + 0.35 * confidence.clamp(0.0, 1.0) + 0.20 * size_score).clamp(0.05, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_transform_maps_eyes_onto_canonical_arcface_template() {
        // Synthetic rotated + scaled face eyes in a 400x400 image
        let src = vec![(140.0f32, 160.0), (220.0, 175.0)];
        let dst = vec![ARCFACE_TEMPLATE_5PT[0], ARCFACE_TEMPLATE_5PT[1]];
        let (a, b, tx, ty) = estimate_similarity_2d(&src, &dst).unwrap();

        for i in 0..2 {
            let mx = a * src[i].0 - b * src[i].1 + tx;
            let my = b * src[i].0 + a * src[i].1 + ty;
            assert!(
                (mx - dst[i].0).abs() < 1e-3 && (my - dst[i].1).abs() < 1e-3,
                "eye {i} mapped to ({mx}, {my}), expected {:?}",
                dst[i]
            );
        }
    }

    #[test]
    fn scrfd_stride_decoding_and_tiled_grid_work() {
        let tiles = tile_regions_3x2();
        assert_eq!(tiles.len(), 6);
        for &(x, y, w, h) in &tiles {
            assert!(x >= 0.0 && y >= 0.0 && x + w <= 1.0001 && y + h <= 1.0001);
            assert!(w > 0.33 && h > 0.50);
        }

        // Single high-confidence anchor at stride 32, cell (gx=5, gy=4), anchor 0
        // Grid = 640 / 32 = 20 -> idx = (4 * 20 + 5) * 2 = 170
        let n = 20 * 20 * 2;
        let mut scores = vec![0.01f32; n];
        let mut bboxes = vec![0.0f32; n * 4];
        let mut kps = vec![0.0f32; n * 10];
        let idx = 170usize;
        scores[idx] = 0.94;
        // Anchor center = (160, 128), box = ±1.5*32 = ±48 -> [112..208, 80..176]
        bboxes[idx * 4] = 1.5;
        bboxes[idx * 4 + 1] = 1.5;
        bboxes[idx * 4 + 2] = 1.5;
        bboxes[idx * 4 + 3] = 1.5;
        // Eyes at (-0.5*32, -0.3*32) and (+0.5*32, -0.3*32)
        kps[idx * 10] = -0.5;
        kps[idx * 10 + 1] = -0.3;
        kps[idx * 10 + 2] = 0.5;
        kps[idx * 10 + 3] = -0.3;

        let dets = decode_scrfd_stride(
            32,
            640,
            0.5, // original image 1280x1280 -> scale=0.5
            1280.0,
            1280.0,
            &scores,
            &bboxes,
            Some(&kps),
            0.5,
        );
        assert_eq!(dets.len(), 1);
        let d = dets[0];
        assert!(d.confidence > 0.9);
        let lm = d.landmarks.expect("5-pt landmarks decoded");
        assert!(lm.left_eye.0 < lm.right_eye.0);
        // Eye x = (160 ± 16) / 0.5 / 1280 = 0.225 and 0.275
        assert!((lm.left_eye.0 - 0.225).abs() < 1e-3);
        assert!((lm.right_eye.0 - 0.275).abs() < 1e-3);
    }

    #[test]
    fn auraface_input_packing_matches_rgb_nchw_contract() {
        let mut img = RgbImage::new(112, 112);
        // Channel-asymmetric pixel: R=255 (+1.0), G=127.5 (0.0), B=0 (-1.0)
        img.put_pixel(0, 0, image::Rgb([255, 128, 0]));
        let tensor = prepare_auraface_input(&img);
        assert_eq!(tensor.len(), 3 * 112 * 112);
        let plane = 112 * 112;
        assert!((tensor[0] - 1.0).abs() < 1e-4, "R channel must be plane 0");
        assert!(tensor[plane].abs() < 0.01, "G channel must be plane 1");
        assert!((tensor[2 * plane] + 1.0).abs() < 1e-4, "B channel must be plane 2");
    }

    #[test]
    #[ignore]
    fn smoke_test_scrfd_real_onnx_inference() {
        let path = PathBuf::from(
            std::env::var("APA_TEST_SCRFD_PATH")
                .unwrap_or_else(|_| "/tmp/test_scrfd_10g.onnx".to_string()),
        );
        verify_model_sha256(&path, SCRFD_10G_SPEC.sha256).expect("SCRFD SHA-256 matches");
        let session = Arc::new(Mutex::new(build_ort_session(&path).expect("load SCRFD")));
        let img = RgbImage::from_pixel(800, 600, image::Rgb([120, 110, 100]));
        let dets = run_scrfd_on_rgb(&session, &img, 0.5).expect("SCRFD inference runs cleanly");
        assert!(dets.is_empty(), "blank image should yield 0 faces, got {}", dets.len());
    }
}
