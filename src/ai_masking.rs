//! ML / Vision services matching SwiftUI `AIMaskModelStore`, `AIMaskGuidedFilter`,
//! `BiRefNetSegmenter`, `SkySegmenter`, `SAM2Segmenter`, `SAM2MatteCleanup`, `NumberDetection` /
//! `FaceJerseyScanConfirmation`, and `ClothingFeatureService`.
//!
//! - Uses `ort` (ONNX Runtime with CoreML EP on macOS, CPU cross-platform) for optional,
//!   on-demand SHA-256–pinned open-license models downloaded into `models_dir()`:
//!   - **Subject & Background:** BiRefNet Lite 1024 (`onnx-community/BiRefNet_lite-ONNX`, MIT)
//!   - **Sky:** SkySeg U²-Net (`JianyuanWang/skyseg`, MIT) + Oklab Color Guided Filter
//!   - **Object & Person Selection:** SAM 2.1 Hiera Large (`latolukasz/sam2.1-hiera-large-onnx`,
//!     Apache-2.0) + tuned `sigma = 0.5` matte cleanup + Oklab Color Guided Filter
//! - Provides deterministic, fast pure-Rust fallback segmentation (also Oklab Guided-Filter
//!   refined), torso clothing feature matching, and jersey/bib ROI + roster matching so every
//!   workflow functions immediately cross-platform even before downloading optional ONNX weights.

use crate::ai_assist::base64_encode;
use crate::face_models::{build_ort_session, models_dir, verify_model_sha256};
use crate::faces::FaceBox;
use crate::teams::{MatchSetupConfig, Team};
use anyhow::{Context, Result, anyhow};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use image::RgbImage;
use ort::session::{Session, SessionInputValue};
use ort::value::TensorRef;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

// ─────────────────────────────────────────────────────────────────────────────
// 1. On-Demand, SHA-256–Pinned ONNX AI Mask Model Registry
// ─────────────────────────────────────────────────────────────────────────────

pub const BIREFNET_LITE_FILENAME: &str = "birefnet_lite_1024.onnx";
pub const SKYSEG_FILENAME: &str = "skyseg.onnx";
pub const SAM2_1_LARGE_ENCODER_FILENAME: &str = "sam2_1_hiera_large_encoder.onnx";
pub const SAM2_1_LARGE_DECODER_FILENAME: &str = "sam2_1_hiera_large_decoder.onnx";
/// Legacy manually-placed SAM2 Hiera-Tiny filenames still recognized as fallback.
pub const SAM2_ENCODER_FILENAME: &str = "sam2_hiera_tiny_encoder.onnx";
pub const SAM2_DECODER_FILENAME: &str = "sam2_hiera_tiny_decoder.onnx";
pub const JERSEY_OCR_FILENAME: &str = "jersey_ocr.onnx";
pub const CLOTHING_REID_FILENAME: &str = "osnet_x0_25.onnx";

/// Optional on-demand ONNX models that upgrade Develop's AI masking tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiMaskModelKind {
    Subject,
    Sky,
    Object,
}

impl AiMaskModelKind {
    pub const ALL: [Self; 3] = [Self::Subject, Self::Sky, Self::Object];

    pub fn spec(self) -> &'static AiMaskModelSpec {
        match self {
            Self::Subject => &BIREFNET_LITE_SPEC,
            Self::Sky => &SKYSEG_SPEC,
            Self::Object => &SAM2_1_LARGE_SPEC,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AiMaskModelArtifact {
    #[allow(dead_code)]
    pub title: &'static str,
    pub filename: &'static str,
    pub download_url: &'static str,
    pub byte_count: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct AiMaskModelSpec {
    pub kind: AiMaskModelKind,
    pub title: &'static str,
    pub model_title: &'static str,
    pub license_name: &'static str,
    pub repository: &'static str,
    #[allow(dead_code)]
    pub revision: &'static str,
    pub detail: &'static str,
    pub artifacts: &'static [AiMaskModelArtifact],
}

impl AiMaskModelSpec {
    pub fn total_bytes(&self) -> u64 {
        self.artifacts.iter().map(|a| a.byte_count).sum()
    }

    pub fn approx_mb(&self) -> u64 {
        (self.total_bytes() + 500_000) / 1_000_000
    }
}

/// Pinned MIT ONNX conversion of `ZhengPeng7/BiRefNet_lite` (1024×1024 FP32).
pub const BIREFNET_LITE_ARTIFACTS: &[AiMaskModelArtifact] = &[AiMaskModelArtifact {
    title: "BiRefNet Lite 1024 ONNX",
    filename: BIREFNET_LITE_FILENAME,
    download_url: "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba131738a16dff04aab8bdf8dc32e3ac1/onnx/model.onnx",
    byte_count: 224_005_088,
    sha256: "5600024376f572a557870a5eb0afb1e5961636bef4e1e22132025467d0f03333",
}];

pub const BIREFNET_LITE_SPEC: AiMaskModelSpec = AiMaskModelSpec {
    kind: AiMaskModelKind::Subject,
    title: "Subject & Background",
    model_title: "BiRefNet Lite 1024",
    license_name: "MIT",
    repository: "onnx-community/BiRefNet_lite-ONNX",
    revision: "de15b22ba131738a16dff04aab8bdf8dc32e3ac1",
    detail: "High-resolution 1024×1024 alpha matte for one-click Subject and Background masks, including fine hair and edges.",
    artifacts: BIREFNET_LITE_ARTIFACTS,
};

/// Pinned MIT ONNX export of `JianyuanWang/skyseg` (U²-Net 320×320).
pub const SKYSEG_ARTIFACTS: &[AiMaskModelArtifact] = &[AiMaskModelArtifact {
    title: "SkySeg U²-Net ONNX",
    filename: SKYSEG_FILENAME,
    download_url: "https://huggingface.co/JianyuanWang/skyseg/resolve/3ba8c6df1d9ba9ff26f637c7ba9568ac11a9aa7f/skyseg.onnx",
    byte_count: 175_997_079,
    sha256: "ab9c34c64c3d821220a2886a4a06da4642ffa14d5b30e8d5339056a089aa1d39",
}];

pub const SKYSEG_SPEC: AiMaskModelSpec = AiMaskModelSpec {
    kind: AiMaskModelKind::Sky,
    title: "Sky",
    model_title: "SkySeg (U²-Net)",
    license_name: "MIT",
    repository: "JianyuanWang/skyseg",
    revision: "3ba8c6df1d9ba9ff26f637c7ba9568ac11a9aa7f",
    detail: "Dedicated sky segmentation paired with Oklab color-guided edge refinement for clean horizons, trees, and rooflines.",
    artifacts: SKYSEG_ARTIFACTS,
};

/// Pinned Apache-2.0 ONNX export of Meta's `sam2.1_hiera_large` encoder + prompt decoder.
pub const SAM2_1_LARGE_ARTIFACTS: &[AiMaskModelArtifact] = &[
    AiMaskModelArtifact {
        title: "SAM 2.1 Large Image Encoder",
        filename: SAM2_1_LARGE_ENCODER_FILENAME,
        download_url: "https://huggingface.co/latolukasz/sam2.1-hiera-large-onnx/resolve/ccbb4af967bbb9dcf2c40472f6d97c930e35910a/encoder.onnx",
        byte_count: 852_451_097,
        sha256: "f18538735868c076b715d5abbdf1a9d5fb4b0939c00be9db42d6b3808cdd3251",
    },
    AiMaskModelArtifact {
        title: "SAM 2.1 Large Mask Decoder",
        filename: SAM2_1_LARGE_DECODER_FILENAME,
        download_url: "https://huggingface.co/latolukasz/sam2.1-hiera-large-onnx/resolve/ccbb4af967bbb9dcf2c40472f6d97c930e35910a/decoder.onnx",
        byte_count: 16_519_627,
        sha256: "014ac31e9037238ee027d6399d932dafe80c15ae711aee564976b94383b4ffa1",
    },
];

pub const SAM2_1_LARGE_SPEC: AiMaskModelSpec = AiMaskModelSpec {
    kind: AiMaskModelKind::Object,
    title: "Object Selection",
    model_title: "SAM 2.1 Large",
    license_name: "Apache-2.0",
    repository: "latolukasz/sam2.1-hiera-large-onnx",
    revision: "ccbb4af967bbb9dcf2c40472f6d97c930e35910a",
    detail: "Meta's Segment Anything 2.1 Large for click and drag-box selection of any object, refined with Oklab color-guided edges.",
    artifacts: SAM2_1_LARGE_ARTIFACTS,
};

pub const AI_MASK_MODEL_SPECS: [&AiMaskModelSpec; 3] =
    [&BIREFNET_LITE_SPEC, &SKYSEG_SPEC, &SAM2_1_LARGE_SPEC];

fn file_present_min_size(path: &Path, min_bytes: u64) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= min_bytes)
        .unwrap_or(false)
}

pub fn is_ai_mask_model_installed(kind: AiMaskModelKind) -> bool {
    let dir = models_dir();
    let spec = kind.spec();
    let installed_pinned = spec
        .artifacts
        .iter()
        .all(|art| file_present_min_size(&dir.join(art.filename), 100_000));
    if installed_pinned {
        return true;
    }
    if kind == AiMaskModelKind::Object {
        return file_present_min_size(&dir.join(SAM2_ENCODER_FILENAME), 100_000)
            && file_present_min_size(&dir.join(SAM2_DECODER_FILENAME), 100_000);
    }
    false
}

fn sam2_installed_paths() -> Option<(PathBuf, PathBuf, bool)> {
    let dir = models_dir();
    let large_enc = dir.join(SAM2_1_LARGE_ENCODER_FILENAME);
    let large_dec = dir.join(SAM2_1_LARGE_DECODER_FILENAME);
    if file_present_min_size(&large_enc, 100_000) && file_present_min_size(&large_dec, 100_000) {
        return Some((large_enc, large_dec, true));
    }
    let tiny_enc = dir.join(SAM2_ENCODER_FILENAME);
    let tiny_dec = dir.join(SAM2_DECODER_FILENAME);
    if file_present_min_size(&tiny_enc, 100_000) && file_present_min_size(&tiny_dec, 100_000) {
        return Some((tiny_enc, tiny_dec, false));
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiMaskModelStatus {
    pub subject_installed: bool,
    pub sky_installed: bool,
    pub object_installed: bool,
    pub object_is_large: bool,
}

impl AiMaskModelStatus {
    pub fn probe() -> Self {
        let sam = sam2_installed_paths();
        Self {
            subject_installed: is_ai_mask_model_installed(AiMaskModelKind::Subject),
            sky_installed: is_ai_mask_model_installed(AiMaskModelKind::Sky),
            object_installed: sam.is_some(),
            object_is_large: sam.as_ref().is_some_and(|(_, _, is_large)| *is_large),
        }
    }

    pub fn is_installed(self, kind: AiMaskModelKind) -> bool {
        match kind {
            AiMaskModelKind::Subject => self.subject_installed,
            AiMaskModelKind::Sky => self.sky_installed,
            AiMaskModelKind::Object => self.object_installed,
        }
    }

    pub fn all_installed(self) -> bool {
        self.subject_installed && self.sky_installed && self.object_installed
    }

    pub fn any_installed(self) -> bool {
        self.subject_installed || self.sky_installed || self.object_installed
    }

    pub fn missing_approx_mb(self) -> u64 {
        let missing_bytes: u64 = AiMaskModelKind::ALL
            .into_iter()
            .filter(|&k| !self.is_installed(k))
            .map(|k| k.spec().total_bytes())
            .sum();
        (missing_bytes + 500_000) / 1_000_000
    }

    /// The optional model that would upgrade `target` and is not yet installed, so the AI Mask
    /// inspector can offer an inline download button (PR #167). Legacy SAM 2 Tiny installs still
    /// offer the SAM 2.1 Large upgrade.
    pub fn downloadable_kind_for_target(self, target: AiMaskTarget) -> Option<AiMaskModelKind> {
        match target {
            AiMaskTarget::Subject | AiMaskTarget::Background => {
                (!self.subject_installed).then_some(AiMaskModelKind::Subject)
            }
            AiMaskTarget::Sky => (!self.sky_installed).then_some(AiMaskModelKind::Sky),
            AiMaskTarget::Object | AiMaskTarget::PointPrompt | AiMaskTarget::Person => {
                (!self.object_is_large).then_some(AiMaskModelKind::Object)
            }
        }
    }

    /// Subtle Develop-inspector caption explaining which backend runs for `target`.
    pub fn caption_for_target(self, target: AiMaskTarget) -> &'static str {
        match target {
            AiMaskTarget::Subject | AiMaskTarget::Background => {
                if self.subject_installed {
                    "Using BiRefNet Lite 1024 (ONNX) for high-resolution subject and hair edges."
                } else {
                    "Using built-in saliency + Oklab Guided Filter. Download BiRefNet Lite for finer hair and edges."
                }
            }
            AiMaskTarget::Sky => {
                if self.sky_installed {
                    "Using SkySeg (U²-Net ONNX) with Oklab color-guided edge refinement."
                } else {
                    "Using built-in sky detector + Oklab Guided Filter. Download SkySeg for neural one-click Sky masking."
                }
            }
            AiMaskTarget::Object | AiMaskTarget::PointPrompt => {
                if self.object_is_large {
                    "Using SAM 2.1 Large (ONNX) with Oklab color-guided edges. Click or drag a box around any object."
                } else if self.object_installed {
                    "Using SAM 2 ONNX with Oklab color-guided edges. Click or drag a box around any object."
                } else {
                    "Using built-in interactive segmenter + Oklab Guided Filter. Download SAM 2.1 Large for click and drag-box object selection."
                }
            }
            AiMaskTarget::Person => {
                if self.object_is_large {
                    "Using SAM 2.1 Large (ONNX) + detected faces. Click or drag a box around a person."
                } else {
                    "Using detected face anchors + Oklab Guided Filter. Download SAM 2.1 Large for neural person cutouts."
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisionModelStatus {
    pub birefnet_installed: bool,
    pub skyseg_installed: bool,
    pub sam2_installed: bool,
    pub jersey_ocr_installed: bool,
    pub clothing_reid_installed: bool,
}

impl VisionModelStatus {
    pub fn probe() -> Self {
        let dir = models_dir();
        let ok = |name: &str| file_present_min_size(&dir.join(name), 10_000);
        let ai = AiMaskModelStatus::probe();
        Self {
            birefnet_installed: ai.subject_installed,
            skyseg_installed: ai.sky_installed,
            sam2_installed: ai.object_installed,
            jersey_ocr_installed: ok(JERSEY_OCR_FILENAME),
            clothing_reid_installed: ok(CLOTHING_REID_FILENAME),
        }
    }

    #[allow(dead_code)]
    pub fn sam2_backend_label(self) -> &'static str {
        if self.sam2_installed {
            "SAM 2.1 Large ONNX (ort + CoreML)"
        } else {
            "Built-in Fast Segmenter + Oklab Guided Filter (download SAM 2.1 Large in Settings to upgrade)"
        }
    }
}

/// Live byte progress for one AI mask model install, shared between the download worker and the
/// UI (Develop canvas download overlay, PR #167).
#[derive(Debug, Default)]
pub struct AiMaskDownloadProgress {
    downloaded_bytes: AtomicU64,
    verifying: AtomicBool,
}

impl AiMaskDownloadProgress {
    /// Bytes already on disk for this model (completed artifacts plus the in-flight temp file).
    pub fn downloaded_bytes(&self) -> u64 {
        self.downloaded_bytes.load(Ordering::Relaxed)
    }

    /// Overall fraction `0.0..=1.0` of `kind`'s total pinned byte count.
    pub fn fraction(&self, kind: AiMaskModelKind) -> f32 {
        let total = kind.spec().total_bytes().max(1);
        (self.downloaded_bytes() as f64 / total as f64).clamp(0.0, 1.0) as f32
    }

    /// `true` while a fully downloaded artifact is being SHA-256 verified and installed.
    pub fn is_verifying(&self) -> bool {
        self.verifying.load(Ordering::Relaxed)
    }

    fn set_downloaded(&self, bytes: u64) {
        self.downloaded_bytes.store(bytes, Ordering::Relaxed);
    }

    fn set_verifying(&self, verifying: bool) {
        self.verifying.store(verifying, Ordering::Relaxed);
    }
}

static AI_MASK_ACTIVE_DOWNLOADS: AtomicUsize = AtomicUsize::new(0);

struct AiMaskActiveDownloadGuard;

impl AiMaskActiveDownloadGuard {
    fn new() -> Self {
        AI_MASK_ACTIVE_DOWNLOADS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for AiMaskActiveDownloadGuard {
    fn drop(&mut self) {
        AI_MASK_ACTIVE_DOWNLOADS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// On quit: stop running AI mask model downloads and briefly wait until each has killed its
/// `curl` child and deleted its partial file, so no orphaned transfer or temp file is left.
pub fn cancel_ai_mask_downloads_and_wait(cancel: &AtomicBool, timeout: std::time::Duration) {
    cancel.store(true, Ordering::Relaxed);
    let deadline = std::time::Instant::now() + timeout;
    while AI_MASK_ACTIVE_DOWNLOADS.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Download and SHA-256–verify every artifact of an optional AI mask model into `models_dir()`.
/// When `progress` is given it is updated with on-disk byte counts while curl runs.
pub fn download_and_verify_ai_mask_model(
    kind: AiMaskModelKind,
    cancel: &AtomicBool,
    progress: Option<&AiMaskDownloadProgress>,
) -> Result<Vec<PathBuf>> {
    let _active = AiMaskActiveDownloadGuard::new();
    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("Model download cancelled"));
    }
    let dir = models_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("create models directory {}", dir.display()))?;
    let spec = kind.spec();
    let mut installed = Vec::with_capacity(spec.artifacts.len());
    let mut completed_bytes: u64 = 0;

    for art in spec.artifacts {
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("Model download cancelled"));
        }
        let final_path = dir.join(art.filename);
        if final_path.is_file() {
            if let Some(p) = progress {
                p.set_verifying(true);
            }
            let already_verified = verify_model_sha256(&final_path, art.sha256).is_ok();
            if let Some(p) = progress {
                p.set_verifying(false);
            }
            if already_verified {
                completed_bytes += art.byte_count;
                if let Some(p) = progress {
                    p.set_downloaded(completed_bytes);
                }
                installed.push(final_path);
                continue;
            }
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_path = dir.join(format!(
            ".{}.download_{}_{nanos}.tmp",
            art.filename,
            std::process::id()
        ));

        let mut cmd = Command::new("curl");
        cmd.arg("--location")
            .arg("--fail")
            .arg("--silent")
            .arg("--show-error")
            .arg("--connect-timeout")
            .arg("20")
            // Abort stalled transfers (< 1 KB/s for 60 s) instead of a fixed wall-clock budget,
            // so the ~850 MB SAM 2.1 encoder still completes on slow connections.
            .arg("--speed-limit")
            .arg("1024")
            .arg("--speed-time")
            .arg("60")
            .arg("--max-time")
            .arg("7200")
            .arg("-o")
            .arg(&tmp_path)
            .arg(art.download_url)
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
            if let Some(p) = progress {
                let partial = std::fs::metadata(&tmp_path)
                    .map(|m| m.len().min(art.byte_count))
                    .unwrap_or(0);
                p.set_downloaded(completed_bytes + partial);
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
                art.filename,
                if stderr.is_empty() {
                    format!("curl exit {}", output.status)
                } else {
                    stderr
                }
            ));
        }

        if let Some(p) = progress {
            p.set_downloaded(completed_bytes + art.byte_count);
            p.set_verifying(true);
        }
        let verified = verify_model_sha256(&tmp_path, art.sha256);
        if let Some(p) = progress {
            p.set_verifying(false);
        }
        if let Err(err) = verified {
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
        completed_bytes += art.byte_count;
        installed.push(final_path);
    }

    unload_ai_mask_session(kind);
    Ok(installed)
}

/// Remove an optional AI mask model from disk and unload its cached ONNX session(s).
pub fn remove_ai_mask_model(kind: AiMaskModelKind) -> Result<()> {
    unload_ai_mask_session(kind);
    let dir = models_dir();
    for art in kind.spec().artifacts {
        let p = dir.join(art.filename);
        if p.exists() {
            std::fs::remove_file(&p)?;
        }
    }
    if kind == AiMaskModelKind::Object {
        for legacy in [SAM2_ENCODER_FILENAME, SAM2_DECODER_FILENAME] {
            let p = dir.join(legacy);
            if p.exists() {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. Runtime-Agnostic AI Mask Types & Portable XMP Codecs
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMaskTarget {
    #[default]
    Subject,
    Background,
    Sky,
    Object,
    Person,
    /// Legacy alias retained for existing sidecars; behaves as interactive click/box selection.
    PointPrompt,
}

impl AiMaskTarget {
    pub const ONE_CLICK_CASES: [Self; 3] = [Self::Subject, Self::Sky, Self::Background];
    pub const INTERACTIVE_CASES: [Self; 2] = [Self::Object, Self::Person];
    #[allow(dead_code)]
    pub const ALL: [Self; 6] = [
        Self::Subject,
        Self::Sky,
        Self::Background,
        Self::Object,
        Self::Person,
        Self::PointPrompt,
    ];

    pub fn is_one_click(self) -> bool {
        matches!(self, Self::Subject | Self::Background | Self::Sky)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Subject => "Subject",
            Self::Background => "Background",
            Self::Sky => "Sky",
            Self::Object => "Object",
            Self::Person => "Person",
            Self::PointPrompt => "Object",
        }
    }

    pub fn default_layer_name(self) -> &'static str {
        match self {
            Self::Subject => "Subject Mask",
            Self::Background => "Background Mask",
            Self::Sky => "Sky Mask",
            Self::Object | Self::PointPrompt => "Object Mask",
            Self::Person => "Person Mask",
        }
    }

    #[allow(dead_code)]
    pub fn xmp_code(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Background => "background",
            Self::Sky => "sky",
            Self::Object | Self::PointPrompt => "object",
            Self::Person => "person",
        }
    }

    #[allow(dead_code)]
    pub fn from_xmp_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "subject" => Some(Self::Subject),
            "background" => Some(Self::Background),
            "sky" => Some(Self::Sky),
            "object" | "automatic" | "point_prompt" => Some(Self::Object),
            "person" => Some(Self::Person),
            _ => None,
        }
    }
}

/// Which of SAM 2.1's three nested proposals (part → larger part → whole) an interactive AI mask uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMaskSelectionSize {
    #[default]
    #[serde(alias = "automatic")]
    Auto,
    Small,
    Medium,
    Large,
}

impl AiMaskSelectionSize {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Small, Self::Medium, Self::Large];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
        }
    }

    /// Index into SAM's candidates sorted by area, or `None` for the best-scoring candidate.
    pub fn candidate_rank(self) -> Option<usize> {
        match self {
            Self::Auto => None,
            Self::Small => Some(0),
            Self::Medium => Some(1),
            Self::Large => Some(2),
        }
    }

    #[allow(dead_code)]
    pub fn xmp_code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }

    #[allow(dead_code)]
    pub fn from_xmp_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Some(Self::Auto),
            "small" => Some(Self::Small),
            "medium" => Some(Self::Medium),
            "large" => Some(Self::Large),
            _ => None,
        }
    }
}

/// Interactive SAM 2.1 point prompt in normalized `[0..=1]` top-left coordinates.
/// Left-click adds `positive = true` (include); right-click adds `positive = false` (exclude).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AiMaskPoint {
    pub x: f32,
    pub y: f32,
    pub positive: bool,
}

impl AiMaskPoint {
    /// Upper bound for persisted and replayed points, matching SwiftUI `AIMaskPromptPoint.maximumCount`.
    pub const MAXIMUM_COUNT: usize = 64;

    /// Compact XMP form matching SwiftUI `AIMaskPrompts`: `+x,y;-x,y` with six decimals.
    pub fn encode_xmp_list(points: &[Self]) -> String {
        points
            .iter()
            .take(Self::MAXIMUM_COUNT)
            .map(|pt| {
                let sign = if pt.positive { '+' } else { '-' };
                format!(
                    "{sign}{:.6},{:.6}",
                    pt.x.clamp(0.0, 1.0),
                    pt.y.clamp(0.0, 1.0)
                )
            })
            .collect::<Vec<_>>()
            .join(";")
    }

    /// Lenient inverse of `encode_xmp_list`: drops malformed entries, clamps to `[0, 1]`.
    #[allow(dead_code)]
    pub fn decode_xmp_list(value: &str) -> Vec<Self> {
        let mut out = Vec::new();
        for entry in value.split(';').take(Self::MAXIMUM_COUNT) {
            let trimmed = entry.trim();
            let Some(first) = trimmed.chars().next() else {
                continue;
            };
            if first != '+' && first != '-' {
                continue;
            }
            let rest = &trimmed[1..];
            let mut parts = rest.split(',');
            let (Some(xs), Some(ys), None) = (parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let (Ok(x), Ok(y)) = (xs.trim().parse::<f32>(), ys.trim().parse::<f32>()) else {
                continue;
            };
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            out.push(Self {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
                positive: first == '+',
            });
        }
        out
    }
}

/// User-drawn bounding box prompting an interactive AI mask (top-left normalized `[0..=1]`).
/// Runtime-agnostic and XMP-compatible (`AIMaskBox = "x,y,w,h"`) with the SwiftUI macOS app.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AiMaskPromptBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl AiMaskPromptBox {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Option<Self> {
        if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
            return None;
        }
        let min_x = x.clamp(0.0, 1.0);
        let min_y = y.clamp(0.0, 1.0);
        let max_x = (x + width).clamp(min_x, 1.0);
        let max_y = (y + height).clamp(min_y, 1.0);
        let w = max_x - min_x;
        let h = max_y - min_y;
        if w <= 1e-4 || h <= 1e-4 {
            return None;
        }
        Some(Self {
            x: min_x,
            y: min_y,
            width: w,
            height: h,
        })
    }

    pub fn from_corners(a: (f32, f32), b: (f32, f32)) -> Option<Self> {
        let min_x = a.0.min(b.0).clamp(0.0, 1.0);
        let min_y = a.1.min(b.1).clamp(0.0, 1.0);
        let max_x = a.0.max(b.0).clamp(0.0, 1.0);
        let max_y = a.1.max(b.1).clamp(0.0, 1.0);
        Self::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }

    pub fn min_x(self) -> f32 {
        self.x
    }

    pub fn min_y(self) -> f32 {
        self.y
    }

    pub fn max_x(self) -> f32 {
        (self.x + self.width).clamp(0.0, 1.0)
    }

    pub fn max_y(self) -> f32 {
        (self.y + self.height).clamp(0.0, 1.0)
    }

    pub fn center(self) -> (f32, f32) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    pub fn project_into_crop(self, c: crate::edits::CropRect) -> Option<Self> {
        let c = c.sanitized();
        let x0 = (self.x - c.x) / c.w;
        let y0 = (self.y - c.y) / c.h;
        let x1 = (self.x + self.width - c.x) / c.w;
        let y1 = (self.y + self.height - c.y) / c.h;
        Self::from_corners((x0, y0), (x1, y1))
    }

    /// Compact XMP form matching SwiftUI `AIMaskBox`: `x,y,w,h` with six decimals.
    pub fn encode_xmp(self) -> String {
        format!(
            "{:.6},{:.6},{:.6},{:.6}",
            self.x, self.y, self.width, self.height
        )
    }

    #[allow(dead_code)]
    pub fn decode_xmp(value: &str) -> Option<Self> {
        let mut parts = value.trim().split(',');
        let (Some(xs), Some(ys), Some(ws), Some(hs), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return None;
        };
        let x = xs.trim().parse::<f32>().ok()?;
        let y = ys.trim().parse::<f32>().ok()?;
        let w = ws.trim().parse::<f32>().ok()?;
        let h = hs.trim().parse::<f32>().ok()?;
        Self::new(x, y, w, h)
    }
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let mut i = 0;
    while i < bytes.len() {
        let b0 = *bytes.get(i)?;
        let b1 = *bytes.get(i + 1)?;
        let v0 = val(b0)?;
        let v1 = val(b1)?;
        let b2 = bytes.get(i + 2).copied().unwrap_or(b'=');
        let b3 = bytes.get(i + 3).copied().unwrap_or(b'=');
        out.push((v0 << 2) | (v1 >> 4));
        if b2 != b'=' {
            let v2 = val(b2)?;
            out.push((v1 << 4) | (v2 >> 2));
            if b3 != b'=' {
                let v3 = val(b3)?;
                out.push((v2 << 6) | v3);
            }
        }
        i += 4;
    }
    Some(out)
}

mod alpha_bytes_serde {
    use super::*;
    use serde::de::{SeqAccess, Visitor};

    pub fn serialize<S: Serializer>(bytes: &Vec<u8>, serializer: S) -> Result<S::Ok, S::Error> {
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
        if enc.write_all(bytes).is_ok()
            && let Ok(compressed) = enc.finish()
        {
            let encoded = format!("z:{}", base64_encode(&compressed));
            return serializer.serialize_str(&encoded);
        }
        bytes.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        struct AlphaVisitor;
        impl<'de> Visitor<'de> for AlphaVisitor {
            type Value = Vec<u8>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a zlib+base64 string or array of u8 alpha bytes")
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Vec<u8>, E> {
                let b64 = v.strip_prefix("z:").unwrap_or(v);
                let compressed = base64_decode(b64)
                    .ok_or_else(|| E::custom("invalid base64 in AI mask alpha"))?;
                let mut dec = ZlibDecoder::new(compressed.as_slice());
                let mut out = Vec::new();
                dec.read_to_end(&mut out)
                    .map_err(|e| E::custom(format!("zlib decode AI mask alpha: {e}")))?;
                Ok(out)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<u8>, A::Error> {
                let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(byte) = seq.next_element::<u8>()? {
                    out.push(byte);
                }
                Ok(out)
            }
        }
        deserializer.deserialize_any(AlphaVisitor)
    }
}

/// Resolution-independent AI alpha matte stored on `MaskLayer` (typically 256–512px long edge,
/// serialized compactly via zlib+base64 in XMP and backward-compatible with legacy byte arrays).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiMaskAlpha {
    pub width: u16,
    pub height: u16,
    #[serde(with = "alpha_bytes_serde")]
    pub alpha_u8: Vec<u8>,
}

impl AiMaskAlpha {
    /// Sample bilinearly interpolated alpha in `[0.0..=1.0]` at normalized `(nx, ny)`.
    #[inline]
    pub fn sample(&self, nx: f32, ny: f32) -> f32 {
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || self.alpha_u8.len() < w * h {
            return 0.0;
        }
        let fx = nx.clamp(0.0, 1.0) * (w - 1) as f32;
        let fy = ny.clamp(0.0, 1.0) * (h - 1) as f32;
        let x0 = (fx.floor() as usize).min(w - 1);
        let y0 = (fy.floor() as usize).min(h - 1);
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let v00 = self.alpha_u8[y0 * w + x0] as f32;
        let v10 = self.alpha_u8[y0 * w + x1] as f32;
        let v01 = self.alpha_u8[y1 * w + x0] as f32;
        let v11 = self.alpha_u8[y1 * w + x1] as f32;

        let top = v00 * (1.0 - tx) + v10 * tx;
        let bot = v01 * (1.0 - tx) + v11 * tx;
        ((top * (1.0 - ty) + bot * ty) / 255.0).clamp(0.0, 1.0)
    }

    /// Resample this alpha matte into a cropped normalized rectangle so AI masks (and AI
    /// Anonymizer redactions) stay aligned with the subject when a photo is cropped.
    pub fn crop(&self, crop: crate::edits::CropRect) -> Self {
        let c = crop.sanitized();
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || c.is_full() {
            return self.clone();
        }
        let mut out = vec![0u8; w * h];
        let inv_w = if w > 1 { 1.0 / (w - 1) as f32 } else { 0.0 };
        let inv_h = if h > 1 { 1.0 / (h - 1) as f32 } else { 0.0 };
        for y in 0..h {
            let src_y = c.y + (y as f32 * inv_h) * c.h;
            for x in 0..w {
                let src_x = c.x + (x as f32 * inv_w) * c.w;
                let a = if (0.0..=1.0).contains(&src_x) && (0.0..=1.0).contains(&src_y) {
                    self.sample(src_x, src_y)
                } else {
                    0.0
                };
                out[y * w + x] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        Self {
            width: self.width,
            height: self.height,
            alpha_u8: out,
        }
    }
}

/// Apply non-destructive levels (`black_point`, `white_point`) and resolution-independent Gaussian
/// blur (`blur_radius` as a fraction of the mask's long edge, `0.0..=0.02`) to a rasterized mask.
pub fn apply_ai_matte_refinement(
    mask: &mut [f32],
    w: usize,
    h: usize,
    black_point: f32,
    white_point: f32,
    blur_radius: f32,
) {
    if w == 0 || h == 0 || mask.len() < w * h {
        return;
    }
    let bp = black_point.clamp(0.0, 0.99);
    let wp = white_point.clamp((bp + 0.01).min(1.0), 1.0);
    if bp > 1e-4 || wp < 0.9999 {
        let inv_span = 1.0 / (wp - bp).max(1e-4);
        for v in mask.iter_mut() {
            *v = ((*v - bp) * inv_span).clamp(0.0, 1.0);
        }
    }
    let blur = blur_radius.clamp(0.0, 0.02);
    if blur > 1e-5 {
        let sigma = (blur * w.max(h) as f32).clamp(0.4, 24.0);
        let blurred = gaussian_blur_2d(mask, w, h, sigma);
        mask.copy_from_slice(&blurred);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. Oklab Color Guided Filter & Shared Tensor Resampling (He et al. 2013)
// ─────────────────────────────────────────────────────────────────────────────

fn srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0.0f32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let s = i as f32 / 255.0;
            *slot = if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            };
        }
        table
    })
}

/// Exact O(N) separable box filter with valid-window border normalization using `f64` prefix sums.
fn box_filter_separable(
    input: &[f32],
    width: usize,
    height: usize,
    radius: usize,
    scratch: &mut [f32],
    prefix: &mut [f64],
) -> Vec<f32> {
    // Horizontal pass into `scratch`
    for y in 0..height {
        let row = y * width;
        prefix[0] = 0.0;
        for x in 0..width {
            prefix[x + 1] = prefix[x] + input[row + x] as f64;
        }
        for x in 0..width {
            let lo = x.saturating_sub(radius);
            let hi = (x + radius).min(width - 1);
            scratch[row + x] = ((prefix[hi + 1] - prefix[lo]) / (hi - lo + 1) as f64) as f32;
        }
    }

    // Vertical pass into `output`
    let mut output = vec![0.0f32; width * height];
    for x in 0..width {
        prefix[0] = 0.0;
        for y in 0..height {
            prefix[y + 1] = prefix[y] + scratch[y * width + x] as f64;
        }
        for y in 0..height {
            let lo = y.saturating_sub(radius);
            let hi = (y + radius).min(height - 1);
            output[y * width + x] = ((prefix[hi + 1] - prefix[lo]) / (hi - lo + 1) as f64) as f32;
        }
    }
    output
}

/// Per-image Oklab guide and inverse covariance matrices for the Fast Guided Filter
/// (He & Sun 2015). Everything here depends only on the photograph (plus radius/epsilon), so it is
/// cached per guide and reused across clicks, refinements, and Sky/Object masks on the same photo,
/// skipping the Oklab conversion and 9 of the 13 box filters (SwiftUI `AIMaskGuidedFilter`).
#[derive(Debug, Clone)]
struct PreparedOklabGuide {
    width: usize,
    height: usize,
    sub_width: usize,
    sub_height: usize,
    sub_radius: usize,
    full_l: Vec<f32>,
    full_a: Vec<f32>,
    full_b: Vec<f32>,
    sub_l: Vec<f32>,
    sub_a: Vec<f32>,
    sub_b: Vec<f32>,
    mean_l: Vec<f32>,
    mean_a: Vec<f32>,
    mean_b: Vec<f32>,
    /// Symmetric 3×3 inverse of `(Σ + εI)` at each (sub-sampled) pixel.
    inv00: Vec<f32>,
    inv01: Vec<f32>,
    inv02: Vec<f32>,
    inv11: Vec<f32>,
    inv12: Vec<f32>,
    inv22: Vec<f32>,
}

impl PreparedOklabGuide {
    fn is_subsampled(&self) -> bool {
        self.sub_width != self.width || self.sub_height != self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OklabGuideCacheKey {
    width: usize,
    height: usize,
    radius: usize,
    epsilon_bits: u32,
    fingerprint: u64,
}

/// FNV-1a fingerprint of the guide pixels so the cache never serves another photo's guide.
fn guide_fingerprint(guide_rgb: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for chunk in guide_rgb.chunks(8) {
        let mut word = [0u8; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        hash ^= u64::from_le_bytes(word);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^ guide_rgb.len() as u64
}

fn oklab_guide_cache() -> &'static Mutex<Option<(OklabGuideCacheKey, Arc<PreparedOklabGuide>)>> {
    static CACHE: OnceLock<Mutex<Option<(OklabGuideCacheKey, Arc<PreparedOklabGuide>)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Drop the cached Oklab guide (e.g. when leaving Develop) to release its memory.
#[allow(dead_code)]
pub fn clear_oklab_guide_cache() {
    if let Ok(mut slot) = oklab_guide_cache().lock() {
        *slot = None;
    }
}

fn cached_oklab_guide(
    guide_rgb: &[u8],
    width: usize,
    height: usize,
    radius: usize,
    epsilon: f32,
) -> Arc<PreparedOklabGuide> {
    let key = OklabGuideCacheKey {
        width,
        height,
        radius,
        epsilon_bits: epsilon.to_bits(),
        fingerprint: guide_fingerprint(guide_rgb),
    };
    if let Ok(slot) = oklab_guide_cache().lock()
        && let Some((cached_key, guide)) = slot.as_ref()
        && *cached_key == key
    {
        return Arc::clone(guide);
    }
    let built = Arc::new(prepare_oklab_guide(guide_rgb, width, height, radius, epsilon));
    if let Ok(mut slot) = oklab_guide_cache().lock() {
        *slot = Some((key, Arc::clone(&built)));
    }
    built
}

/// 2×2 average downsample into `out_width × out_height` (edge pixels replicate).
fn downsample_2x(
    input: &[f32],
    width: usize,
    height: usize,
    out_width: usize,
    out_height: usize,
) -> Vec<f32> {
    let mut result = vec![0.0f32; out_width * out_height];
    for y in 0..out_height {
        let y0 = (y * 2).min(height - 1);
        let y1 = (y0 + 1).min(height - 1);
        let row0 = y0 * width;
        let row1 = y1 * width;
        let dst_row = y * out_width;
        for x in 0..out_width {
            let x0 = (x * 2).min(width - 1);
            let x1 = (x0 + 1).min(width - 1);
            result[dst_row + x] = 0.25
                * (input[row0 + x0] + input[row0 + x1] + input[row1 + x0] + input[row1 + x1]);
        }
    }
    result
}

/// `align_corners = false` bilinear upsample of a coefficient plane.
fn upsample_bilinear_plane(
    input: &[f32],
    in_width: usize,
    in_height: usize,
    out_width: usize,
    out_height: usize,
) -> Vec<f32> {
    let taps = |in_count: usize, out_count: usize| -> Vec<(usize, usize, f32)> {
        (0..out_count)
            .map(|index| {
                let source = (index as f32 + 0.5) * in_count as f32 / out_count as f32 - 0.5;
                let clamped = source.clamp(0.0, (in_count - 1) as f32);
                let lower = clamped.floor() as usize;
                let upper = (lower + 1).min(in_count - 1);
                (lower, upper, clamped - lower as f32)
            })
            .collect()
    };
    let cols = taps(in_width, out_width);
    let rows = taps(in_height, out_height);
    let mut result = vec![0.0f32; out_width * out_height];
    for (y, &(top, bottom, fy)) in rows.iter().enumerate() {
        let top_row = top * in_width;
        let bottom_row = bottom * in_width;
        let dst_row = y * out_width;
        for (x, &(left, right, fx)) in cols.iter().enumerate() {
            let upper = input[top_row + left] * (1.0 - fx) + input[top_row + right] * fx;
            let lower = input[bottom_row + left] * (1.0 - fx) + input[bottom_row + right] * fx;
            result[dst_row + x] = upper * (1.0 - fy) + lower * fy;
        }
    }
    result
}

fn prepare_oklab_guide(
    guide_rgb: &[u8],
    width: usize,
    height: usize,
    radius: usize,
    epsilon: f32,
) -> PreparedOklabGuide {
    let count = width * height;
    let lut = srgb_to_linear_lut();
    let mut full_l = vec![0.0f32; count];
    let mut full_a = vec![0.0f32; count];
    let mut full_b = vec![0.0f32; count];

    for i in 0..count {
        let base = i * 3;
        let r = lut[guide_rgb[base] as usize];
        let g = lut[guide_rgb[base + 1] as usize];
        let b = lut[guide_rgb[base + 2] as usize];

        let lms_l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
            .max(0.0)
            .cbrt();
        let lms_m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
            .max(0.0)
            .cbrt();
        let lms_s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
            .max(0.0)
            .cbrt();

        full_l[i] = 0.2104542553 * lms_l + 0.7936177850 * lms_m - 0.0040720468 * lms_s;
        full_a[i] = 1.9779984951 * lms_l - 2.4285922050 * lms_m + 0.4505937099 * lms_s;
        full_b[i] = 0.0259040371 * lms_l + 0.7827717662 * lms_m - 0.8086757660 * lms_s;
    }

    // Fast Guided Filter (He & Sun 2015): solve the linear coefficients at half resolution for
    // masks larger than 128 px and upsample them onto the full-res Oklab channels (~4× faster).
    let use_subsample = width.max(height) > 128 && radius >= 2;
    let sub_width = if use_subsample { width.div_ceil(2).max(1) } else { width };
    let sub_height = if use_subsample { height.div_ceil(2).max(1) } else { height };
    let sub_radius = if use_subsample { (radius / 2).max(1) } else { radius };
    let sub_count = sub_width * sub_height;

    let (sub_l, sub_a, sub_b) = if use_subsample {
        (
            downsample_2x(&full_l, width, height, sub_width, sub_height),
            downsample_2x(&full_a, width, height, sub_width, sub_height),
            downsample_2x(&full_b, width, height, sub_width, sub_height),
        )
    } else {
        (full_l.clone(), full_a.clone(), full_b.clone())
    };

    let mut scratch = vec![0.0f32; sub_count];
    let mut temp = vec![0.0f32; sub_count];
    let mut prefix = vec![0.0f64; sub_width.max(sub_height) + 1];

    let mean_l = box_filter_separable(&sub_l, sub_width, sub_height, sub_radius, &mut scratch, &mut prefix);
    let mean_a = box_filter_separable(&sub_a, sub_width, sub_height, sub_radius, &mut scratch, &mut prefix);
    let mean_b = box_filter_separable(&sub_b, sub_width, sub_height, sub_radius, &mut scratch, &mut prefix);

    let mut product_box = |u: &[f32], v: &[f32]| -> Vec<f32> {
        for i in 0..sub_count {
            temp[i] = u[i] * v[i];
        }
        box_filter_separable(&temp, sub_width, sub_height, sub_radius, &mut scratch, &mut prefix)
    };

    let corr_ll = product_box(&sub_l, &sub_l);
    let corr_la = product_box(&sub_l, &sub_a);
    let corr_lb = product_box(&sub_l, &sub_b);
    let corr_aa = product_box(&sub_a, &sub_a);
    let corr_ab = product_box(&sub_a, &sub_b);
    let corr_bb = product_box(&sub_b, &sub_b);

    let mut inv00 = vec![0.0f32; sub_count];
    let mut inv01 = vec![0.0f32; sub_count];
    let mut inv02 = vec![0.0f32; sub_count];
    let mut inv11 = vec![0.0f32; sub_count];
    let mut inv12 = vec![0.0f32; sub_count];
    let mut inv22 = vec![0.0f32; sub_count];

    let eps = epsilon.max(1e-7) as f64;
    for i in 0..sub_count {
        let ml = mean_l[i] as f64;
        let ma = mean_a[i] as f64;
        let mb = mean_b[i] as f64;

        let v_ll = corr_ll[i] as f64 - ml * ml + eps;
        let v_la = corr_la[i] as f64 - ml * ma;
        let v_lb = corr_lb[i] as f64 - ml * mb;
        let v_aa = corr_aa[i] as f64 - ma * ma + eps;
        let v_ab = corr_ab[i] as f64 - ma * mb;
        let v_bb = corr_bb[i] as f64 - mb * mb + eps;

        let c00 = v_aa * v_bb - v_ab * v_ab;
        let c01 = -(v_la * v_bb - v_ab * v_lb);
        let c02 = v_la * v_ab - v_aa * v_lb;
        let c11 = v_ll * v_bb - v_lb * v_lb;
        let c12 = -(v_ll * v_ab - v_la * v_lb);
        let c22 = v_ll * v_aa - v_la * v_la;

        let det = v_ll * c00 + v_la * c01 + v_lb * c02;
        if det > 1e-18 {
            let inv_det = 1.0 / det;
            inv00[i] = (c00 * inv_det) as f32;
            inv01[i] = (c01 * inv_det) as f32;
            inv02[i] = (c02 * inv_det) as f32;
            inv11[i] = (c11 * inv_det) as f32;
            inv12[i] = (c12 * inv_det) as f32;
            inv22[i] = (c22 * inv_det) as f32;
        }
    }

    PreparedOklabGuide {
        width,
        height,
        sub_width,
        sub_height,
        sub_radius,
        full_l,
        full_a,
        full_b,
        sub_l,
        sub_a,
        sub_b,
        mean_l,
        mean_a,
        mean_b,
        inv00,
        inv01,
        inv02,
        inv11,
        inv12,
        inv22,
    }
}

fn apply_oklab_guide(mask: &[f32], guide: &PreparedOklabGuide) -> Vec<f32> {
    let subsampled = guide.is_subsampled();
    let (sw, sh, sr) = (guide.sub_width, guide.sub_height, guide.sub_radius);
    let sub_count = sw * sh;
    let sub_p_owned;
    let sub_p: &[f32] = if subsampled {
        sub_p_owned = downsample_2x(mask, guide.width, guide.height, sw, sh);
        &sub_p_owned
    } else {
        mask
    };

    let mut scratch = vec![0.0f32; sub_count];
    let mut temp = vec![0.0f32; sub_count];
    let mut prefix = vec![0.0f64; sw.max(sh) + 1];

    let mean_p = box_filter_separable(sub_p, sw, sh, sr, &mut scratch, &mut prefix);
    let mut product_box = |u: &[f32], v: &[f32]| -> Vec<f32> {
        for i in 0..sub_count {
            temp[i] = u[i] * v[i];
        }
        box_filter_separable(&temp, sw, sh, sr, &mut scratch, &mut prefix)
    };
    let corr_lp = product_box(&guide.sub_l, sub_p);
    let corr_ap = product_box(&guide.sub_a, sub_p);
    let corr_bp = product_box(&guide.sub_b, sub_p);

    let mut coeff_l = vec![0.0f32; sub_count];
    let mut coeff_a = vec![0.0f32; sub_count];
    let mut coeff_b = vec![0.0f32; sub_count];
    let mut bias = vec![0.0f32; sub_count];

    for i in 0..sub_count {
        let mp = mean_p[i];
        let cov_lp = corr_lp[i] - guide.mean_l[i] * mp;
        let cov_ap = corr_ap[i] - guide.mean_a[i] * mp;
        let cov_bp = corr_bp[i] - guide.mean_b[i] * mp;

        let al = guide.inv00[i] * cov_lp + guide.inv01[i] * cov_ap + guide.inv02[i] * cov_bp;
        let aa = guide.inv01[i] * cov_lp + guide.inv11[i] * cov_ap + guide.inv12[i] * cov_bp;
        let ab = guide.inv02[i] * cov_lp + guide.inv12[i] * cov_ap + guide.inv22[i] * cov_bp;

        coeff_l[i] = al;
        coeff_a[i] = aa;
        coeff_b[i] = ab;
        bias[i] = mp - (al * guide.mean_l[i] + aa * guide.mean_a[i] + ab * guide.mean_b[i]);
    }

    let mean_cl = box_filter_separable(&coeff_l, sw, sh, sr, &mut scratch, &mut prefix);
    let mean_ca = box_filter_separable(&coeff_a, sw, sh, sr, &mut scratch, &mut prefix);
    let mean_cb = box_filter_separable(&coeff_b, sw, sh, sr, &mut scratch, &mut prefix);
    let mean_bias = box_filter_separable(&bias, sw, sh, sr, &mut scratch, &mut prefix);

    let (up_l, up_a, up_b, up_bias) = if subsampled {
        let (w, h) = (guide.width, guide.height);
        (
            upsample_bilinear_plane(&mean_cl, sw, sh, w, h),
            upsample_bilinear_plane(&mean_ca, sw, sh, w, h),
            upsample_bilinear_plane(&mean_cb, sw, sh, w, h),
            upsample_bilinear_plane(&mean_bias, sw, sh, w, h),
        )
    } else {
        (mean_cl, mean_ca, mean_cb, mean_bias)
    };

    let full_count = guide.width * guide.height;
    let mut output = vec![0.0f32; full_count];
    for i in 0..full_count {
        let value = up_l[i] * guide.full_l[i]
            + up_a[i] * guide.full_a[i]
            + up_b[i] * guide.full_b[i]
            + up_bias[i];
        output[i] = value.clamp(0.0, 1.0);
    }
    output
}

/// Fast 3-channel Oklab color Guided Filter operating on top-to-bottom sRGB `RGB8` guide pixels
/// (`width * height * 3` bytes) and a `[0, 1]` mask buffer of size `width * height`. Coefficients
/// are solved at half resolution above 128 px, and the per-photo guide is cached so repeated
/// refinements of the same image only pay for the 4 mask-dependent box filters.
/// Matches SwiftUI `AIMaskGuidedFilter.refine`.
pub fn guided_filter_oklab_refine_rgb(
    mask: &[f32],
    guide_rgb: &[u8],
    width: usize,
    height: usize,
    radius: usize,
    epsilon: f32,
) -> Vec<f32> {
    let count = width * height;
    if width == 0
        || height == 0
        || radius == 0
        || mask.len() != count
        || guide_rgb.len() != count * 3
    {
        return mask.to_vec();
    }
    let guide = cached_oklab_guide(guide_rgb, width, height, radius, epsilon);
    apply_oklab_guide(mask, &guide)
}

/// Resize `guide` to `width × height` and refine `mask` against its Oklab edges.
pub fn guided_filter_oklab_refine(
    mask: &[f32],
    guide: &RgbImage,
    width: usize,
    height: usize,
    radius: usize,
    epsilon: f32,
) -> Vec<f32> {
    if width == 0 || height == 0 || mask.len() != width * height {
        return mask.to_vec();
    }
    let resized = if guide.width() as usize == width && guide.height() as usize == height {
        guide.clone()
    } else {
        image::imageops::resize(
            guide,
            width as u32,
            height as u32,
            image::imageops::FilterType::Triangle,
        )
    };
    guided_filter_oklab_refine_rgb(mask, resized.as_raw(), width, height, radius, epsilon)
}

/// Shared ImageNet-normalized NCHW float32 RGB tensor prep for BiRefNet, SkySeg, and SAM 2.1.
pub fn prepare_imagenet_nchw(rgb: &RgbImage, side: usize) -> Vec<f32> {
    let resized = if rgb.width() as usize == side && rgb.height() as usize == side {
        rgb.clone()
    } else {
        image::imageops::resize(
            rgb,
            side as u32,
            side as u32,
            image::imageops::FilterType::Triangle,
        )
    };
    let raw = resized.as_raw();
    let plane = side * side;
    let mut out = vec![0.0f32; 3 * plane];
    let inv255 = 1.0f32 / 255.0;
    let mean_r = 0.485f32;
    let inv_std_r = 1.0f32 / 0.229;
    let mean_g = 0.456f32;
    let inv_std_g = 1.0f32 / 0.224;
    let mean_b = 0.406f32;
    let inv_std_b = 1.0f32 / 0.225;

    for i in 0..plane {
        let base = i * 3;
        out[i] = (raw[base] as f32 * inv255 - mean_r) * inv_std_r;
        out[plane + i] = (raw[base + 1] as f32 * inv255 - mean_g) * inv_std_g;
        out[2 * plane + i] = (raw[base + 2] as f32 * inv255 - mean_b) * inv_std_b;
    }
    out
}

/// Bilinearly resamples a square `side × side` top-to-bottom `[0, 1]` plane onto `width × height`
/// using `align_corners = false` pixel-center alignment (matching SwiftUI `AIMaskImageTensor`).
pub fn resample_bilinear_align_false(
    plane: &[f32],
    side: usize,
    width: usize,
    height: usize,
) -> Vec<f32> {
    if side == 0 || width == 0 || height == 0 || plane.len() < side * side {
        return Vec::new();
    }
    let taps = |count: usize| -> Vec<(usize, usize, f32)> {
        (0..count)
            .map(|idx| {
                let src = ((idx as f32 + 0.5) * side as f32 / count as f32 - 0.5)
                    .clamp(0.0, (side - 1) as f32);
                let lo = src.floor() as usize;
                let hi = (lo + 1).min(side - 1);
                (lo, hi, src - lo as f32)
            })
            .collect()
    };
    let cols = taps(width);
    let rows = taps(height);
    let mut out = vec![0.0f32; width * height];
    for y in 0..height {
        let (top, bot, fy) = rows[y];
        let top_row = top * side;
        let bot_row = bot * side;
        for x in 0..width {
            let (left, right, fx) = cols[x];
            let upper = plane[top_row + left] * (1.0 - fx) + plane[top_row + right] * fx;
            let lower = plane[bot_row + left] * (1.0 - fx) + plane[bot_row + right] * fx;
            out[y * width + x] = (upper * (1.0 - fy) + lower * fy).clamp(0.0, 1.0);
        }
    }
    out
}

/// Bilinearly upsample SAM 2.1's `side × side` logits into `[0, 1]` coverage via the `[-1, 1]`
/// edge ramp before Oklab Guided Filter refinement.
pub fn upsample_sam_logits_to_matte(
    logits: &[f32],
    side: usize,
    width: usize,
    height: usize,
) -> Vec<f32> {
    if side == 0 || width == 0 || height == 0 || logits.len() < side * side {
        return Vec::new();
    }
    let taps = |count: usize| -> Vec<(usize, usize, f32)> {
        (0..count)
            .map(|idx| {
                let src = ((idx as f32 + 0.5) * side as f32 / count as f32 - 0.5)
                    .clamp(0.0, (side - 1) as f32);
                let lo = src.floor() as usize;
                let hi = (lo + 1).min(side - 1);
                (lo, hi, src - lo as f32)
            })
            .collect()
    };
    let cols = taps(width);
    let rows = taps(height);
    let mut out = vec![0.0f32; width * height];
    for y in 0..height {
        let (top, bot, fy) = rows[y];
        let top_row = top * side;
        let bot_row = bot * side;
        for x in 0..width {
            let (left, right, fx) = cols[x];
            let upper = logits[top_row + left] * (1.0 - fx) + logits[top_row + right] * fx;
            let lower = logits[bot_row + left] * (1.0 - fx) + logits[bot_row + right] * fx;
            let logit = upper * (1.0 - fy) + lower * fy;
            out[y * width + x] = ((logit + 1.0) * 0.5).clamp(0.0, 1.0);
        }
    }
    out
}

fn gaussian_blur_2d(values: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    if width == 0 || height == 0 || values.len() < width * height || sigma <= 1e-4 {
        return values.to_vec();
    }
    let radius = (sigma * 3.0).ceil() as isize;
    let mut kernel = Vec::with_capacity((2 * radius + 1) as usize);
    let denom = 2.0 * sigma * sigma;
    let mut total = 0.0f32;
    for offset in -radius..=radius {
        let w = (-(offset * offset) as f32 / denom).exp();
        kernel.push(w);
        total += w;
    }
    for w in &mut kernel {
        *w /= total.max(1e-6);
    }

    let mut horiz = vec![0.0f32; width * height];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let mut sum = 0.0f32;
            for offset in -radius..=radius {
                let xx = (x as isize + offset).clamp(0, width as isize - 1) as usize;
                sum += values[row + xx] * kernel[(offset + radius) as usize];
            }
            horiz[row + x] = sum;
        }
    }

    let mut out = vec![0.0f32; width * height];
    for y in 0..height {
        for x in 0..width {
            let mut sum = 0.0f32;
            for offset in -radius..=radius {
                let yy = (y as isize + offset).clamp(0, height as isize - 1) as usize;
                sum += horiz[yy * width + x] * kernel[(offset + radius) as usize];
            }
            out[y * width + x] = sum;
        }
    }
    out
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. SAM 2.1 Matte Cleanup & Candidate Selection (Exact SwiftUI Port)
// ─────────────────────────────────────────────────────────────────────────────

pub const SAM2_LOW_RES_SIDE: usize = 256;
/// Gentle Gaussian sigma in logit cells (`0.5` — down from `1.0` so corners & thin edges survive).
pub const SAM2_SMOOTHING_SIGMA: f32 = 0.5;
/// Enclosed holes smaller than 1% of the 256×256 grid are filled.
pub const SAM2_MAXIMUM_HOLE_FRACTION: f64 = 0.01;
/// Settled logit magnitude written into removed islands and filled holes.
pub const SAM2_SETTLED_LOGIT: f32 = 2.0;
/// Candidates scoring under 50% of the best IoU prediction are skipped for Small/Medium/Large.
pub const SAM2_PLAUSIBLE_SCORE_FRACTION: f32 = 0.5;

#[derive(Debug, Clone)]
pub struct Sam2LowResolutionMask {
    pub logits: Vec<f32>,
    pub score: f32,
}

impl Sam2LowResolutionMask {
    pub fn area(&self) -> usize {
        self.logits.iter().filter(|&&v| v > 0.0).count()
    }
}

#[derive(Debug, Clone)]
pub struct Sam2Prediction {
    pub candidates: Vec<Sam2LowResolutionMask>,
    pub best_index: usize,
}

impl Sam2Prediction {
    pub fn from_unsorted(mut unsorted: Vec<Sam2LowResolutionMask>) -> Self {
        if unsorted.is_empty() {
            return Self {
                candidates: Vec::new(),
                best_index: 0,
            };
        }
        let best_raw = unsorted
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.score.total_cmp(&b.score))
            .map(|(i, _)| i)
            .unwrap_or(0);
        let mut indexed: Vec<(usize, usize, Sam2LowResolutionMask)> = unsorted
            .drain(..)
            .enumerate()
            .map(|(orig_i, m)| (orig_i, m.area(), m))
            .collect();
        indexed.sort_by_key(|&(_, area, _)| area);
        let best_index = indexed
            .iter()
            .position(|(orig_i, _, _)| *orig_i == best_raw)
            .unwrap_or(0);
        let candidates = indexed.into_iter().map(|(_, _, m)| m).collect();
        Self {
            candidates,
            best_index,
        }
    }

    pub fn candidate(&self, size: AiMaskSelectionSize) -> Option<&Sam2LowResolutionMask> {
        if self.candidates.is_empty() {
            return None;
        }
        let best = self.best_index.min(self.candidates.len() - 1);
        let Some(rank) = size.candidate_rank() else {
            return Some(&self.candidates[best]);
        };
        let threshold = self.candidates[best].score * SAM2_PLAUSIBLE_SCORE_FRACTION;
        let plausible: Vec<usize> = (0..self.candidates.len())
            .filter(|&i| i == best || self.candidates[i].score >= threshold)
            .collect();
        let chosen = match rank {
            0 => plausible[0],
            1 => plausible[plausible.len() / 2],
            _ => plausible[plausible.len() - 1],
        };
        Some(&self.candidates[chosen])
    }
}

struct ConnectedComponents {
    labels: Vec<i32>,
    sizes: Vec<usize>,
    touches_edge: Vec<bool>,
}

fn connected_components_4(mask: &[bool], side: usize) -> ConnectedComponents {
    let mut labels = vec![-1i32; mask.len()];
    let mut sizes = Vec::new();
    let mut touches_edge = Vec::new();
    let mut stack = Vec::new();

    for seed in 0..mask.len() {
        if !mask[seed] || labels[seed] >= 0 {
            continue;
        }
        let label = sizes.len() as i32;
        let mut size = 0usize;
        let mut edge = false;
        labels[seed] = label;
        stack.push(seed);
        while let Some(idx) = stack.pop() {
            size += 1;
            let x = idx % side;
            let y = idx / side;
            if x == 0 || y == 0 || x + 1 == side || y + 1 == side {
                edge = true;
            }
            for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx < 0 || ny < 0 || nx >= side as isize || ny >= side as isize {
                    continue;
                }
                let nb = ny as usize * side + nx as usize;
                if mask[nb] && labels[nb] < 0 {
                    labels[nb] = label;
                    stack.push(nb);
                }
            }
        }
        sizes.push(size);
        touches_edge.push(edge);
    }
    ConnectedComponents {
        labels,
        sizes,
        touches_edge,
    }
}

/// Cleans SAM 2.1's `256×256` logit grid: gentle `sigma = 0.5` Gaussian blur, keeps only
/// islands touched by positive clicks (or overlapping the prompt box when box-only), and fills
/// small enclosed holes (`< 1%` of the frame).
pub fn sam2_clean_logits(
    logits: &[f32],
    points: &[AiMaskPoint],
    prompt_box: Option<AiMaskPromptBox>,
) -> Vec<f32> {
    let side = SAM2_LOW_RES_SIDE;
    if logits.len() != side * side {
        return logits.to_vec();
    }
    let cell = |coord: f32| -> usize {
        ((coord * side as f32).floor() as isize).clamp(0, side as isize - 1) as usize
    };

    let mut result = gaussian_blur_2d(logits, side, side, SAM2_SMOOTHING_SIGMA);
    let mut inside: Vec<bool> = result.iter().map(|&v| v > 0.0).collect();

    let islands = connected_components_4(&inside, side);
    let mut kept = std::collections::HashSet::new();
    for pt in points.iter().filter(|p| p.positive) {
        let lbl = islands.labels[cell(pt.y) * side + cell(pt.x)];
        if lbl >= 0 {
            kept.insert(lbl);
        }
    }
    if kept.is_empty()
        && let Some(b) = prompt_box
    {
        let min_x = cell(b.min_x());
        let max_x = cell(b.max_x());
        let min_y = cell(b.min_y());
        let max_y = cell(b.max_y());
        for row in min_y..=max_y {
            for col in min_x..=max_x {
                let lbl = islands.labels[row * side + col];
                if lbl >= 0 {
                    kept.insert(lbl);
                }
            }
        }
    }
    if !kept.is_empty() {
        for idx in 0..inside.len() {
            if inside[idx] && !kept.contains(&islands.labels[idx]) {
                inside[idx] = false;
                result[idx] = result[idx].min(-SAM2_SETTLED_LOGIT);
            }
        }
    }

    let outside: Vec<bool> = inside.iter().map(|&v| !v).collect();
    let holes = connected_components_4(&outside, side);
    let max_hole = ((side * side) as f64 * SAM2_MAXIMUM_HOLE_FRACTION) as usize;
    for idx in 0..inside.len() {
        if !inside[idx] {
            let lbl = holes.labels[idx] as usize;
            if !holes.touches_edge[lbl] && holes.sizes[lbl] < max_hole {
                result[idx] = result[idx].max(SAM2_SETTLED_LOGIT);
            }
        }
    }
    result
}

/// Union (`max`) of SAM logits for an Add click, intersection (`min`) for a Subtract click.
pub fn combine_sam_step(previous: &[f32], step: &[f32], is_positive: bool) -> Vec<f32> {
    if previous.len() != step.len() {
        return step.to_vec();
    }
    previous
        .iter()
        .zip(step.iter())
        .map(|(&a, &b)| if is_positive { a.max(b) } else { a.min(b) })
        .collect()
}

// ─────────────────────────────────────────────────────────────────────────────
// 5. SkySeg Score Normalization (with Sky-Free Peak Guard)
// ─────────────────────────────────────────────────────────────────────────────

pub const SKY_MINIMUM_PEAK_PROBABILITY: f32 = 0.35;

/// Normalizes SkySeg's `side × side` `[0, 1]` score map without amplifying noise on sky-free scenes.
/// Returns `None` if the peak sky probability stays below `SKY_MINIMUM_PEAK_PROBABILITY`.
pub fn normalize_sky_score_map(raw: &[f32], side: usize) -> Option<Vec<f32>> {
    let count = side * side;
    if side == 0 || raw.len() < count {
        return None;
    }
    let mut min_val = f32::INFINITY;
    let mut max_val = f32::NEG_INFINITY;
    for &v in &raw[..count] {
        if !v.is_finite() {
            return None;
        }
        if v < min_val {
            min_val = v;
        }
        if v > max_val {
            max_val = v;
        }
    }
    if max_val < SKY_MINIMUM_PEAK_PROBABILITY {
        return None;
    }
    let floor = min_val.min(0.05);
    let span = (max_val - floor).max(1e-4);
    let mut out = vec![0.0f32; count];
    for i in 0..count {
        out[i] = ((raw[i] - floor) / span).clamp(0.0, 1.0);
    }
    Some(out)
}

// ─────────────────────────────────────────────────────────────────────────────
// 6. Lazy ONNX Runtime Sessions & Image-Fingerprint Caches
// ─────────────────────────────────────────────────────────────────────────────

type SharedSession = Arc<Mutex<Session>>;

fn image_fingerprint(rgb: &RgbImage) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(&mut hash, rgb.width() as u64);
    mix(&mut hash, rgb.height() as u64);
    let raw = rgb.as_raw();
    mix(&mut hash, raw.len() as u64);
    if !raw.is_empty() {
        let step = (raw.len() / 128).max(1);
        let mut i = 0;
        while i < raw.len() {
            mix(&mut hash, raw[i] as u64);
            i += step;
        }
    }
    hash
}

fn birefnet_session_slot() -> &'static RwLock<Option<SharedSession>> {
    static SLOT: OnceLock<RwLock<Option<SharedSession>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

fn skyseg_session_slot() -> &'static RwLock<Option<SharedSession>> {
    static SLOT: OnceLock<RwLock<Option<SharedSession>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

struct Sam2Sessions {
    encoder: SharedSession,
    decoder: SharedSession,
    is_large: bool,
}

fn sam2_sessions_slot() -> &'static RwLock<Option<Arc<Sam2Sessions>>> {
    static SLOT: OnceLock<RwLock<Option<Arc<Sam2Sessions>>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

struct CachedPlane {
    fingerprint: u64,
    data: Vec<f32>,
}

fn birefnet_cache_slot() -> &'static Mutex<Option<CachedPlane>> {
    static CACHE: OnceLock<Mutex<Option<CachedPlane>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn skyseg_cache_slot() -> &'static Mutex<Option<CachedPlane>> {
    static CACHE: OnceLock<Mutex<Option<CachedPlane>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

#[derive(Clone)]
struct Sam2ImageEncoding {
    fingerprint: u64,
    image_embed: Vec<f32>,
    embed_shape: Vec<usize>,
    high_res_0: Vec<f32>,
    hr0_shape: Vec<usize>,
    high_res_1: Vec<f32>,
    hr1_shape: Vec<usize>,
}

fn sam2_encoding_cache_slot() -> &'static Mutex<Option<Sam2ImageEncoding>> {
    static CACHE: OnceLock<Mutex<Option<Sam2ImageEncoding>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

#[derive(Hash, PartialEq, Eq)]
struct SamAccumKey {
    fingerprint: u64,
    points_xmp: String,
    box_xmp: Option<String>,
    size: AiMaskSelectionSize,
}

fn sam2_accum_cache_slot() -> &'static Mutex<VecDeque<(SamAccumKey, Vec<f32>)>> {
    static CACHE: OnceLock<Mutex<VecDeque<(SamAccumKey, Vec<f32>)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::new()))
}

pub fn unload_ai_mask_session(kind: AiMaskModelKind) {
    match kind {
        AiMaskModelKind::Subject => {
            if let Ok(mut g) = birefnet_session_slot().write() {
                *g = None;
            }
            if let Ok(mut c) = birefnet_cache_slot().lock() {
                *c = None;
            }
        }
        AiMaskModelKind::Sky => {
            if let Ok(mut g) = skyseg_session_slot().write() {
                *g = None;
            }
            if let Ok(mut c) = skyseg_cache_slot().lock() {
                *c = None;
            }
        }
        AiMaskModelKind::Object => {
            if let Ok(mut g) = sam2_sessions_slot().write() {
                *g = None;
            }
            if let Ok(mut c) = sam2_encoding_cache_slot().lock() {
                *c = None;
            }
            if let Ok(mut c) = sam2_accum_cache_slot().lock() {
                c.clear();
            }
        }
    }
}

fn get_or_load_single_session(
    slot: &'static RwLock<Option<SharedSession>>,
    path: PathBuf,
    label: &str,
) -> Option<SharedSession> {
    if let Ok(guard) = slot.read()
        && let Some(ref s) = *guard
    {
        return Some(Arc::clone(s));
    }
    if !file_present_min_size(&path, 100_000) {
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
            eprintln!("[apa-ai-mask] Failed to load {label} session: {err}");
            None
        }
    }
}

fn get_or_load_sam2_sessions() -> Option<Arc<Sam2Sessions>> {
    let slot = sam2_sessions_slot();
    if let Ok(guard) = slot.read()
        && let Some(ref s) = *guard
    {
        return Some(Arc::clone(s));
    }
    let (enc_path, dec_path, is_large) = sam2_installed_paths()?;
    let mut guard = slot.write().ok()?;
    if let Some(ref s) = *guard {
        return Some(Arc::clone(s));
    }
    let enc = match build_ort_session(&enc_path) {
        Ok(s) => Arc::new(Mutex::new(s)),
        Err(err) => {
            eprintln!("[apa-ai-mask] Failed to load SAM 2.1 encoder: {err}");
            return None;
        }
    };
    let dec = match build_ort_session(&dec_path) {
        Ok(s) => Arc::new(Mutex::new(s)),
        Err(err) => {
            eprintln!("[apa-ai-mask] Failed to load SAM 2.1 decoder: {err}");
            return None;
        }
    };
    let bundle = Arc::new(Sam2Sessions {
        encoder: enc,
        decoder: dec,
        is_large,
    });
    *guard = Some(Arc::clone(&bundle));
    Some(bundle)
}

fn predict_birefnet_subject_alpha(rgb: &RgbImage) -> Result<Option<Vec<f32>>> {
    const SIDE: usize = 1024;
    let fp = image_fingerprint(rgb);
    if let Ok(cache) = birefnet_cache_slot().lock()
        && let Some(ref entry) = *cache
        && entry.fingerprint == fp
    {
        return Ok(Some(entry.data.clone()));
    }
    let Some(session) = get_or_load_single_session(
        birefnet_session_slot(),
        models_dir().join(BIREFNET_LITE_FILENAME),
        "BiRefNet Lite 1024",
    ) else {
        return Ok(None);
    };

    let input_buf = prepare_imagenet_nchw(rgb, SIDE);
    let tensor = TensorRef::from_array_view(([1usize, 3, SIDE, SIDE], input_buf.as_slice()))
        .map_err(|e| anyhow!("BiRefNet input tensor: {e}"))?;

    let mut guard = session
        .lock()
        .map_err(|_| anyhow!("BiRefNet session mutex poisoned"))?;
    let input_name = guard
        .inputs()
        .first()
        .map(|o| o.name().to_string())
        .unwrap_or_else(|| "input_image".to_string());
    let inputs: Vec<(String, SessionInputValue<'_>)> = vec![(input_name, tensor.into())];
    let outputs = guard
        .run(inputs)
        .map_err(|e| anyhow!("BiRefNet inference failed: {e}"))?;
    let (_, slice) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| anyhow!("BiRefNet output extract: {e}"))?;
    let count = SIDE * SIDE;
    if slice.len() < count {
        return Err(anyhow!("BiRefNet output shorter than 1024×1024"));
    }
    let alpha: Vec<f32> = slice[..count]
        .iter()
        .map(|&x| {
            if x >= 0.0 {
                let z = (-x).exp();
                1.0 / (1.0 + z)
            } else {
                let z = x.exp();
                z / (1.0 + z)
            }
        })
        .collect();

    if let Ok(mut cache) = birefnet_cache_slot().lock() {
        *cache = Some(CachedPlane {
            fingerprint: fp,
            data: alpha.clone(),
        });
    }
    Ok(Some(alpha))
}

fn predict_skyseg_probability(rgb: &RgbImage) -> Result<Option<Option<Vec<f32>>>> {
    const SIDE: usize = 320;
    let fp = image_fingerprint(rgb);
    if let Ok(cache) = skyseg_cache_slot().lock()
        && let Some(ref entry) = *cache
        && entry.fingerprint == fp
    {
        return Ok(Some(Some(entry.data.clone())));
    }
    let Some(session) = get_or_load_single_session(
        skyseg_session_slot(),
        models_dir().join(SKYSEG_FILENAME),
        "SkySeg U²-Net",
    ) else {
        return Ok(None);
    };

    let input_buf = prepare_imagenet_nchw(rgb, SIDE);
    let tensor = TensorRef::from_array_view(([1usize, 3, SIDE, SIDE], input_buf.as_slice()))
        .map_err(|e| anyhow!("SkySeg input tensor: {e}"))?;

    let mut guard = session
        .lock()
        .map_err(|_| anyhow!("SkySeg session mutex poisoned"))?;
    let input_name = guard
        .inputs()
        .first()
        .map(|o| o.name().to_string())
        .unwrap_or_else(|| "input".to_string());
    let inputs: Vec<(String, SessionInputValue<'_>)> = vec![(input_name, tensor.into())];
    let outputs = guard
        .run(inputs)
        .map_err(|e| anyhow!("SkySeg inference failed: {e}"))?;
    let (_, slice) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| anyhow!("SkySeg output extract: {e}"))?;

    let Some(normalized) = normalize_sky_score_map(slice, SIDE) else {
        return Ok(Some(None)); // Model ran, confirmed no sky present
    };

    if let Ok(mut cache) = skyseg_cache_slot().lock() {
        *cache = Some(CachedPlane {
            fingerprint: fp,
            data: normalized.clone(),
        });
    }
    Ok(Some(Some(normalized)))
}

fn encode_sam2_image(
    sessions: &Sam2Sessions,
    rgb: &RgbImage,
    fp: u64,
) -> Result<Sam2ImageEncoding> {
    if let Ok(cache) = sam2_encoding_cache_slot().lock()
        && let Some(ref entry) = *cache
        && entry.fingerprint == fp
    {
        return Ok(entry.clone());
    }

    const SIDE: usize = 1024;
    let input_buf = prepare_imagenet_nchw(rgb, SIDE);
    let tensor = TensorRef::from_array_view(([1usize, 3, SIDE, SIDE], input_buf.as_slice()))
        .map_err(|e| anyhow!("SAM 2.1 encoder input tensor: {e}"))?;

    let mut guard = sessions
        .encoder
        .lock()
        .map_err(|_| anyhow!("SAM 2.1 encoder mutex poisoned"))?;
    let input_name = guard
        .inputs()
        .first()
        .map(|o| o.name().to_string())
        .unwrap_or_else(|| "image".to_string());
    let inputs: Vec<(String, SessionInputValue<'_>)> = vec![(input_name, tensor.into())];
    let outputs = guard
        .run(inputs)
        .map_err(|e| anyhow!("SAM 2.1 encoder inference failed: {e}"))?;

    let mut image_embed: Option<(Vec<f32>, Vec<usize>)> = None;
    let mut high_res_0: Option<(Vec<f32>, Vec<usize>)> = None;
    let mut high_res_1: Option<(Vec<f32>, Vec<usize>)> = None;

    for i in 0..outputs.len() {
        let Ok((shape, slice)) = outputs[i].try_extract_tensor::<f32>() else {
            continue;
        };
        let dims: Vec<usize> = shape.iter().map(|&d| d.max(1) as usize).collect();
        if dims.len() == 4 {
            match (dims[1], dims[2], dims[3]) {
                (256, 64, 64) => image_embed = Some((slice.to_vec(), dims)),
                (32, 256, 256) => high_res_0 = Some((slice.to_vec(), dims)),
                (64, 128, 128) => high_res_1 = Some((slice.to_vec(), dims)),
                _ => {}
            }
        }
    }

    let (image_embed, embed_shape) =
        image_embed.ok_or_else(|| anyhow!("SAM 2.1 encoder missing [1,256,64,64] image_embed"))?;
    let (high_res_0, hr0_shape) =
        high_res_0.ok_or_else(|| anyhow!("SAM 2.1 encoder missing [1,32,256,256] high_res_0"))?;
    let (high_res_1, hr1_shape) =
        high_res_1.ok_or_else(|| anyhow!("SAM 2.1 encoder missing [1,64,128,128] high_res_1"))?;

    let enc = Sam2ImageEncoding {
        fingerprint: fp,
        image_embed,
        embed_shape,
        high_res_0,
        hr0_shape,
        high_res_1,
        hr1_shape,
    };
    if let Ok(mut cache) = sam2_encoding_cache_slot().lock() {
        *cache = Some(enc.clone());
    }
    Ok(enc)
}

fn decode_sam2_prompt(
    sessions: &Sam2Sessions,
    enc: &Sam2ImageEncoding,
    points: &[AiMaskPoint],
    prompt_box: Option<AiMaskPromptBox>,
) -> Result<Sam2Prediction> {
    let mut coords = Vec::with_capacity((points.len() + 2) * 2);
    let mut labels = Vec::with_capacity(points.len() + 2);
    for pt in points {
        coords.push(pt.x.clamp(0.0, 1.0) * 1024.0);
        coords.push(pt.y.clamp(0.0, 1.0) * 1024.0);
        labels.push(if pt.positive { 1.0f32 } else { 0.0f32 });
    }
    if let Some(b) = prompt_box {
        coords.push(b.min_x() * 1024.0);
        coords.push(b.min_y() * 1024.0);
        labels.push(2.0f32);
        coords.push(b.max_x() * 1024.0);
        coords.push(b.max_y() * 1024.0);
        labels.push(3.0f32);
    }
    let n_pts = labels.len();
    if n_pts == 0 {
        return Err(anyhow!("SAM 2.1 decoder requires at least one point or box"));
    }

    let mask_input = vec![0.0f32; SAM2_LOW_RES_SIDE * SAM2_LOW_RES_SIDE];
    let has_mask_input = [0.0f32; 1];
    let orig_im_size = [SAM2_LOW_RES_SIDE as f32, SAM2_LOW_RES_SIDE as f32];

    let mut guard = sessions
        .decoder
        .lock()
        .map_err(|_| anyhow!("SAM 2.1 decoder mutex poisoned"))?;
    let input_names: Vec<String> = guard.inputs().iter().map(|o| o.name().to_string()).collect();

    let mut inputs: Vec<(String, SessionInputValue<'_>)> = Vec::with_capacity(input_names.len());
    for name in &input_names {
        let low = name.to_ascii_lowercase();
        let val: SessionInputValue<'_> = if low.contains("embed") {
            TensorRef::from_array_view((enc.embed_shape.as_slice(), enc.image_embed.as_slice()))
                .map_err(|e| anyhow!("SAM embed tensor: {e}"))?
                .into()
        } else if low.contains("feat") && low.contains('0') {
            TensorRef::from_array_view((enc.hr0_shape.as_slice(), enc.high_res_0.as_slice()))
                .map_err(|e| anyhow!("SAM hr0 tensor: {e}"))?
                .into()
        } else if low.contains("feat") && low.contains('1') {
            TensorRef::from_array_view((enc.hr1_shape.as_slice(), enc.high_res_1.as_slice()))
                .map_err(|e| anyhow!("SAM hr1 tensor: {e}"))?
                .into()
        } else if low.contains("coord") {
            TensorRef::from_array_view(([1usize, n_pts, 2], coords.as_slice()))
                .map_err(|e| anyhow!("SAM point_coords tensor: {e}"))?
                .into()
        } else if low.contains("label") {
            TensorRef::from_array_view(([1usize, n_pts], labels.as_slice()))
                .map_err(|e| anyhow!("SAM point_labels tensor: {e}"))?
                .into()
        } else if low.contains("has_mask") {
            TensorRef::from_array_view(([1usize], has_mask_input.as_slice()))
                .map_err(|e| anyhow!("SAM has_mask_input tensor: {e}"))?
                .into()
        } else if low.contains("mask_input") {
            TensorRef::from_array_view((
                [1usize, 1, SAM2_LOW_RES_SIDE, SAM2_LOW_RES_SIDE],
                mask_input.as_slice(),
            ))
            .map_err(|e| anyhow!("SAM mask_input tensor: {e}"))?
            .into()
        } else if low.contains("orig_im_size") || low.contains("im_size") {
            TensorRef::from_array_view(([2usize], orig_im_size.as_slice()))
                .map_err(|e| anyhow!("SAM orig_im_size tensor: {e}"))?
                .into()
        } else {
            continue;
        };
        inputs.push((name.clone(), val));
    }

    let outputs = guard
        .run(inputs)
        .map_err(|e| anyhow!("SAM 2.1 decoder inference failed: {e}"))?;

    let mut mask_plane: Option<(usize, Vec<f32>)> = None;
    let mut scores: Option<Vec<f32>> = None;

    for i in 0..outputs.len() {
        let Ok((shape, slice)) = outputs[i].try_extract_tensor::<f32>() else {
            continue;
        };
        let dims: Vec<usize> = shape.iter().map(|&d| d.max(1) as usize).collect();
        if dims.len() == 4
            && dims[2] == SAM2_LOW_RES_SIDE
            && dims[3] == SAM2_LOW_RES_SIDE
            && mask_plane.is_none()
        {
            mask_plane = Some((dims[1], slice.to_vec()));
        } else if dims.len() <= 2 && slice.len() <= 8 && scores.is_none() {
            scores = Some(slice.to_vec());
        }
    }

    let (num_masks, raw_masks) =
        mask_plane.ok_or_else(|| anyhow!("SAM 2.1 decoder missing [1,N,256,256] mask output"))?;
    let iou = scores.unwrap_or_else(|| vec![1.0; num_masks]);
    let plane_len = SAM2_LOW_RES_SIDE * SAM2_LOW_RES_SIDE;
    let count = num_masks.min(iou.len()).max(1);
    let mut unsorted = Vec::with_capacity(count);
    for idx in 0..count {
        let start = idx * plane_len;
        let end = start + plane_len;
        if end <= raw_masks.len() {
            unsorted.push(Sam2LowResolutionMask {
                logits: raw_masks[start..end].to_vec(),
                score: iou.get(idx).copied().unwrap_or(0.5),
            });
        }
    }
    Ok(Sam2Prediction::from_unsorted(unsorted))
}

fn accumulated_sam2_logits(
    sessions: &Sam2Sessions,
    rgb: &RgbImage,
    points: &[AiMaskPoint],
    prompt_box: Option<AiMaskPromptBox>,
    size: AiMaskSelectionSize,
) -> Result<Vec<f32>> {
    let fp = image_fingerprint(rgb);
    let enc = encode_sam2_image(sessions, rgb, fp)?;
    let box_xmp = prompt_box.map(|b| b.encode_xmp());

    let lookup = |prefix: &[AiMaskPoint]| -> Option<Vec<f32>> {
        let key = SamAccumKey {
            fingerprint: fp,
            points_xmp: AiMaskPoint::encode_xmp_list(prefix),
            box_xmp: box_xmp.clone(),
            size,
        };
        let guard = sam2_accum_cache_slot().lock().ok()?;
        guard
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    };
    let store = |prefix: &[AiMaskPoint], logits: Vec<f32>| {
        let key = SamAccumKey {
            fingerprint: fp,
            points_xmp: AiMaskPoint::encode_xmp_list(prefix),
            box_xmp: box_xmp.clone(),
            size,
        };
        if let Ok(mut guard) = sam2_accum_cache_slot().lock() {
            if let Some(pos) = guard.iter().position(|(k, _)| *k == key) {
                guard.remove(pos);
            }
            guard.push_back((key, logits));
            while guard.len() > 64 {
                guard.pop_front();
            }
        }
    };

    let mut accumulated: Option<Vec<f32>> = None;

    if let Some(b) = prompt_box {
        if let Some(cached) = lookup(&[]) {
            accumulated = Some(cached);
        } else {
            let pred = decode_sam2_prompt(sessions, &enc, &[], Some(b))?;
            let cand = pred
                .candidate(size)
                .ok_or_else(|| anyhow!("SAM 2.1 returned no mask candidate"))?;
            let cleaned = sam2_clean_logits(&cand.logits, &[], Some(b));
            store(&[], cleaned.clone());
            accumulated = Some(cleaned);
        }
    }

    let capped_len = points.len().min(AiMaskPoint::MAXIMUM_COUNT);
    for count in 1..=capped_len {
        let prefix = &points[..count];
        if let Some(cached) = lookup(prefix) {
            accumulated = Some(cached);
            continue;
        }
        let pred = decode_sam2_prompt(sessions, &enc, prefix, prompt_box)?;
        let cand = pred
            .candidate(size)
            .ok_or_else(|| anyhow!("SAM 2.1 returned no mask candidate"))?;
        let step = sam2_clean_logits(&cand.logits, prefix, prompt_box);
        let combined = match accumulated {
            Some(prev) => combine_sam_step(&prev, &step, prefix[count - 1].positive),
            None => step,
        };
        store(prefix, combined.clone());
        accumulated = Some(combined);
    }

    accumulated.ok_or_else(|| anyhow!("SAM 2.1 requires a prompt point or bounding box"))
}

// ─────────────────────────────────────────────────────────────────────────────
// 7. High-Level AI Mask Generation (ONNX + Oklab Guided Filter + Fallback)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct AiMaskGenerationOutput {
    pub alpha: AiMaskAlpha,
    pub backend_label: &'static str,
    pub no_sky_detected: bool,
}

fn target_matte_dimensions(rgb: &RgbImage, max_long_edge: usize) -> (usize, usize) {
    let iw = rgb.width().max(1) as usize;
    let ih = rgb.height().max(1) as usize;
    let long = iw.max(ih);
    if long <= max_long_edge {
        return (iw, ih);
    }
    let scale = max_long_edge as f32 / long as f32;
    let w = ((iw as f32 * scale).round() as usize).clamp(32, max_long_edge);
    let h = ((ih as f32 * scale).round() as usize).clamp(32, max_long_edge);
    (w, h)
}

fn floats_to_alpha(values: &[f32], w: usize, h: usize) -> AiMaskAlpha {
    let alpha_u8 = values
        .iter()
        .map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    AiMaskAlpha {
        width: w as u16,
        height: h as u16,
        alpha_u8,
    }
}

/// Full photo-editor AI mask generator matching SwiftUI PR #166:
/// - **Subject / Background:** BiRefNet Lite 1024 ONNX (1 pass cached for both) → built-in fallback
/// - **Sky:** SkySeg U²-Net ONNX + peak guard + Oklab Color Guided Filter → built-in sky fallback
/// - **Object / Person:** SAM 2.1 Large ONNX (click + drag-box + size selection + `sigma=0.5`
///   cleanup + accumulation) + Oklab Color Guided Filter → built-in interactive fallback
pub fn generate_ai_mask_with_options(
    rgb: &RgbImage,
    target: AiMaskTarget,
    points: &[AiMaskPoint],
    prompt_box: Option<AiMaskPromptBox>,
    selection_size: AiMaskSelectionSize,
    face_boxes: &[FaceBox],
) -> AiMaskGenerationOutput {
    let (mw, mh) = target_matte_dimensions(rgb, 512);

    match target {
        AiMaskTarget::Subject | AiMaskTarget::Background => {
            let invert = target == AiMaskTarget::Background;
            if let Ok(Some(alpha_1024)) = predict_birefnet_subject_alpha(rgb) {
                let mut resampled = resample_bilinear_align_false(&alpha_1024, 1024, mw, mh);
                if invert {
                    for v in &mut resampled {
                        *v = 1.0 - *v;
                    }
                }
                return AiMaskGenerationOutput {
                    alpha: floats_to_alpha(&resampled, mw, mh),
                    backend_label: "BiRefNet Lite 1024 (ONNX)",
                    no_sky_detected: false,
                };
            }
        }
        AiMaskTarget::Sky => {
            if let Ok(Some(sky_res)) = predict_skyseg_probability(rgb) {
                match sky_res {
                    Some(prob_320) => {
                        let upsampled = resample_bilinear_align_false(&prob_320, 320, mw, mh);
                        let radius = (mw.max(mh) / 76).clamp(6, 14);
                        let refined =
                            guided_filter_oklab_refine(&upsampled, rgb, mw, mh, radius, 1.5e-4);
                        return AiMaskGenerationOutput {
                            alpha: floats_to_alpha(&refined, mw, mh),
                            backend_label: "SkySeg + Oklab Guided Filter (ONNX)",
                            no_sky_detected: false,
                        };
                    }
                    None => {
                        return AiMaskGenerationOutput {
                            alpha: AiMaskAlpha {
                                width: mw as u16,
                                height: mh as u16,
                                alpha_u8: vec![0u8; mw * mh],
                            },
                            backend_label: "SkySeg (ONNX) — no sky detected",
                            no_sky_detected: true,
                        };
                    }
                }
            }
        }
        AiMaskTarget::Object | AiMaskTarget::Person | AiMaskTarget::PointPrompt => {
            // For Person mode with no user prompts yet, derive an automatic box around detected faces
            let auto_person_box = if target == AiMaskTarget::Person
                && points.is_empty()
                && prompt_box.is_none()
                && !face_boxes.is_empty()
            {
                let mut min_x = 1.0f32;
                let mut min_y = 1.0f32;
                let mut max_x = 0.0f32;
                let mut max_y = 0.0f32;
                for fb in face_boxes {
                    let cx = fb.x + fb.w * 0.5;
                    min_x = min_x.min((cx - fb.w * 1.4).clamp(0.0, 1.0));
                    max_x = max_x.max((cx + fb.w * 1.4).clamp(0.0, 1.0));
                    min_y = min_y.min((fb.y - fb.h * 0.4).clamp(0.0, 1.0));
                    max_y = max_y.max((fb.y + fb.h * 3.8).clamp(0.0, 1.0));
                }
                AiMaskPromptBox::from_corners((min_x, min_y), (max_x, max_y))
            } else {
                None
            };
            let eff_box = prompt_box.or(auto_person_box);
            let has_prompts = eff_box.is_some() || points.iter().any(|p| p.positive);
            if has_prompts
                && let Some(sessions) = get_or_load_sam2_sessions()
                && let Ok(logits) =
                    accumulated_sam2_logits(&sessions, rgb, points, eff_box, selection_size)
            {
                let coarse = upsample_sam_logits_to_matte(&logits, SAM2_LOW_RES_SIDE, mw, mh);
                let radius = (mw.max(mh) / 110).clamp(4, 10);
                let refined = guided_filter_oklab_refine(&coarse, rgb, mw, mh, radius, 2.0e-4);
                return AiMaskGenerationOutput {
                    alpha: floats_to_alpha(&refined, mw, mh),
                    backend_label: if sessions.is_large {
                        "SAM 2.1 Large + Oklab Guided Filter (ONNX)"
                    } else {
                        "SAM 2 + Oklab Guided Filter (ONNX)"
                    },
                    no_sky_detected: false,
                };
            }
        }
    }

    // Cross-platform zero-download pure-Rust fallback (Oklab Guided-Filter refined)
    let fallback_alpha =
        generate_ai_mask_fallback(rgb, target, points, prompt_box, face_boxes);
    let no_sky = target == AiMaskTarget::Sky
        && !fallback_alpha.alpha_u8.iter().any(|&v| v >= 128);
    AiMaskGenerationOutput {
        alpha: fallback_alpha,
        backend_label: "Built-in Segmenter + Oklab Guided Filter",
        no_sky_detected: no_sky,
    }
}

/// Backward-compatible convenience entry point using default `Auto` size and no box prompt.
#[allow(dead_code)]
pub fn generate_ai_mask(
    rgb: &RgbImage,
    target: AiMaskTarget,
    points: &[AiMaskPoint],
    face_boxes: &[FaceBox],
) -> AiMaskAlpha {
    generate_ai_mask_with_options(
        rgb,
        target,
        points,
        None,
        AiMaskSelectionSize::Auto,
        face_boxes,
    )
    .alpha
}

fn sample_rgb_norm(img: &RgbImage, nx: f32, ny: f32) -> [f32; 3] {
    let w = img.width().max(1);
    let h = img.height().max(1);
    let px = ((nx.clamp(0.0, 1.0) * (w - 1) as f32).round() as u32).min(w - 1);
    let py = ((ny.clamp(0.0, 1.0) * (h - 1) as f32).round() as u32).min(h - 1);
    let p = img.get_pixel(px, py).0;
    [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]
}

fn rgb_dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    dr * dr * 0.30 + dg * dg * 0.59 + db * db * 0.11
}

fn generate_ai_mask_fallback(
    rgb: &RgbImage,
    target: AiMaskTarget,
    points: &[AiMaskPoint],
    prompt_box: Option<AiMaskPromptBox>,
    face_boxes: &[FaceBox],
) -> AiMaskAlpha {
    let (mw, mh) = target_matte_dimensions(rgb, 192);
    let mut grid = vec![[0.0f32; 3]; mw * mh];
    for y in 0..mh {
        let ny = y as f32 / (mh - 1).max(1) as f32;
        for x in 0..mw {
            let nx = x as f32 / (mw - 1).max(1) as f32;
            grid[y * mw + x] = sample_rgb_norm(rgb, nx, ny);
        }
    }

    let mut mask = vec![0.0f32; mw * mh];

    match target {
        AiMaskTarget::Sky => {
            let mut top_mean = [0.0f32; 3];
            for x in 0..mw {
                let c = grid[x];
                top_mean[0] += c[0];
                top_mean[1] += c[1];
                top_mean[2] += c[2];
            }
            top_mean[0] /= mw as f32;
            top_mean[1] /= mw as f32;
            top_mean[2] /= mw as f32;

            let mut visited = vec![false; mw * mh];
            let mut queue = VecDeque::new();
            for x in 0..mw {
                let c = grid[x];
                let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                let is_skyish = c[2] >= c[0] * 0.85 || luma > 0.55;
                if is_skyish {
                    visited[x] = true;
                    mask[x] = 1.0;
                    queue.push_back((x, 0usize));
                }
            }
            while let Some((x, y)) = queue.pop_front() {
                if y > (mh * 78) / 100 {
                    continue;
                }
                let cur = grid[y * mw + x];
                for (dx, dy) in [(-1isize, 0), (1, 0), (0, 1), (0, -1)] {
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx < 0 || ny < 0 || nx >= mw as isize || ny >= mh as isize {
                        continue;
                    }
                    let ux = nx as usize;
                    let uy = ny as usize;
                    let idx = uy * mw + ux;
                    if visited[idx] {
                        continue;
                    }
                    let nb = grid[idx];
                    let step_d = rgb_dist_sq(cur, nb);
                    let top_d = rgb_dist_sq(top_mean, nb);
                    let luma = 0.299 * nb[0] + 0.587 * nb[1] + 0.114 * nb[2];
                    if step_d < 0.018
                        && (top_d < 0.085 || (nb[2] > nb[0] * 0.95 && luma > 0.42))
                    {
                        visited[idx] = true;
                        let height_fade =
                            (1.0 - (uy as f32 / mh as f32 - 0.58).max(0.0) * 3.0).clamp(0.0, 1.0);
                        mask[idx] = height_fade;
                        queue.push_back((ux, uy));
                    }
                }
            }
        }
        AiMaskTarget::Person => {
            if !face_boxes.is_empty() && prompt_box.is_none() && points.is_empty() {
                for y in 0..mh {
                    let ny = y as f32 / (mh - 1).max(1) as f32;
                    for x in 0..mw {
                        let nx = x as f32 / (mw - 1).max(1) as f32;
                        let mut best = 0.0f32;
                        for fb in face_boxes {
                            let fcx = fb.x + fb.w * 0.5;
                            let fcy = fb.y + fb.h * 0.5;
                            let hx = (nx - fcx) / (fb.w * 0.72).max(0.03);
                            let hy = (ny - fcy) / (fb.h * 0.78).max(0.03);
                            let head =
                                (1.0 - ((hx * hx + hy * hy).sqrt() - 0.85) * 2.5).clamp(0.0, 1.0);
                            let tcy = fb.y + fb.h * 2.15;
                            let tx = (nx - fcx) / (fb.w * 1.45).max(0.06);
                            let ty = (ny - tcy) / (fb.h * 1.65).max(0.08);
                            let torso =
                                (1.0 - ((tx * tx + ty * ty).sqrt() - 0.82) * 2.2).clamp(0.0, 1.0);
                            best = best.max(head).max(torso);
                        }
                        mask[y * mw + x] = best;
                    }
                }
            } else if prompt_box.is_none() && points.is_empty() {
                for y in 0..mh {
                    let ny = y as f32 / (mh - 1).max(1) as f32;
                    for x in 0..mw {
                        let nx = x as f32 / (mw - 1).max(1) as f32;
                        let c = grid[y * mw + x];
                        let skin = if c[0] > 0.32
                            && c[1] > 0.18
                            && c[0] > c[1]
                            && c[1] > c[2] * 0.85
                        {
                            0.85
                        } else {
                            0.0
                        };
                        let dx = (nx - 0.5) / 0.30;
                        let dy = (ny - 0.56) / 0.42;
                        let prior = (1.0 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                        mask[y * mw + x] = (prior * 0.75 + skin * 0.5).clamp(0.0, 1.0);
                    }
                }
            }
        }
        AiMaskTarget::Subject | AiMaskTarget::Background => {
            let mut border_samples = Vec::with_capacity(mw * 2 + mh * 2);
            for x in 0..mw {
                border_samples.push(grid[x]);
                border_samples.push(grid[(mh - 1) * mw + x]);
            }
            for y in 0..mh {
                border_samples.push(grid[y * mw]);
                border_samples.push(grid[y * mw + (mw - 1)]);
            }
            let mut bg_mean = [0.0f32; 3];
            for c in &border_samples {
                bg_mean[0] += c[0];
                bg_mean[1] += c[1];
                bg_mean[2] += c[2];
            }
            let inv = 1.0 / border_samples.len().max(1) as f32;
            bg_mean[0] *= inv;
            bg_mean[1] *= inv;
            bg_mean[2] *= inv;

            let invert = target == AiMaskTarget::Background;
            for y in 0..mh {
                let ny = y as f32 / (mh - 1).max(1) as f32;
                for x in 0..mw {
                    let nx = x as f32 / (mw - 1).max(1) as f32;
                    let c = grid[y * mw + x];
                    let color_sal = (rgb_dist_sq(c, bg_mean).sqrt() * 2.8).clamp(0.0, 1.0);
                    let dx = (nx - 0.5) / 0.46;
                    let dy = (ny - 0.5) / 0.46;
                    let center_w = (1.0 - (dx * dx + dy * dy) * 0.65).clamp(0.08, 1.0);
                    let score = color_sal * 0.72 + center_w * 0.38;
                    let fg = ((score - 0.40) * 3.2).clamp(0.0, 1.0);
                    mask[y * mw + x] = if invert { 1.0 - fg } else { fg };
                }
            }
        }
        AiMaskTarget::Object | AiMaskTarget::PointPrompt => {
            // Interactive Object mode starts from the user's box/click prompts below
        }
    }

    // Apply drag-box foreground/background contrast separation when a prompt box is present
    if let Some(b) = prompt_box {
        let (cx, cy) = b.center();
        let center_col = sample_rgb_norm(rgb, cx, cy);
        let mut ring_col = [0.0f32; 3];
        let mut ring_n = 0.0f32;
        for &(rx, ry) in &[
            ((b.min_x() - 0.03).clamp(0.0, 1.0), cy),
            ((b.max_x() + 0.03).clamp(0.0, 1.0), cy),
            (cx, (b.min_y() - 0.03).clamp(0.0, 1.0)),
            (cx, (b.max_y() + 0.03).clamp(0.0, 1.0)),
        ] {
            let s = sample_rgb_norm(rgb, rx, ry);
            ring_col[0] += s[0];
            ring_col[1] += s[1];
            ring_col[2] += s[2];
            ring_n += 1.0;
        }
        if ring_n > 0.0 {
            ring_col[0] /= ring_n;
            ring_col[1] /= ring_n;
            ring_col[2] /= ring_n;
        }
        let rx = (b.width * 0.52).max(0.02);
        let ry = (b.height * 0.52).max(0.02);
        for y in 0..mh {
            let ny = y as f32 / (mh - 1).max(1) as f32;
            for x in 0..mw {
                let nx = x as f32 / (mw - 1).max(1) as f32;
                let inside_box = nx >= b.min_x()
                    && nx <= b.max_x()
                    && ny >= b.min_y()
                    && ny <= b.max_y();
                if !inside_box {
                    continue;
                }
                let c = grid[y * mw + x];
                let d_fg = rgb_dist_sq(c, center_col).sqrt();
                let d_bg = rgb_dist_sq(c, ring_col).sqrt();
                let dx = (nx - cx) / rx;
                let dy = (ny - cy) / ry;
                let spatial = (1.0 - (dx * dx + dy * dy) * 0.55).clamp(0.15, 1.0);
                let color_pref = ((d_bg - d_fg) * 2.5 + 0.55).clamp(0.0, 1.0);
                let val = (color_pref * 0.65 + spatial * 0.55).clamp(0.0, 1.0);
                mask[y * mw + x] = mask[y * mw + x].max(val);
            }
        }
    }

    // Apply interactive positive (Add) and negative (Subtract) click refinements
    if !points.is_empty() {
        let pos_pts: Vec<(AiMaskPoint, [f32; 3])> = points
            .iter()
            .filter(|p| p.positive)
            .map(|&p| (p, sample_rgb_norm(rgb, p.x, p.y)))
            .collect();
        let neg_pts: Vec<(AiMaskPoint, [f32; 3])> = points
            .iter()
            .filter(|p| !p.positive)
            .map(|&p| (p, sample_rgb_norm(rgb, p.x, p.y)))
            .collect();

        for y in 0..mh {
            let ny = y as f32 / (mh - 1).max(1) as f32;
            for x in 0..mw {
                let nx = x as f32 / (mw - 1).max(1) as f32;
                let c = grid[y * mw + x];
                let mut v = mask[y * mw + x];

                if !pos_pts.is_empty() {
                    let mut best_pos = 0.0f32;
                    for (pt, pc) in &pos_pts {
                        let d_sp = (nx - pt.x).hypot(ny - pt.y);
                        let d_col = rgb_dist_sq(c, *pc).sqrt();
                        let affinity = (-(d_sp * d_sp) / 0.045 - (d_col * d_col) / 0.025).exp();
                        best_pos = best_pos.max(affinity);
                    }
                    if matches!(target, AiMaskTarget::Object | AiMaskTarget::PointPrompt)
                        && prompt_box.is_none()
                    {
                        v = (best_pos * 1.45).clamp(0.0, 1.0);
                    } else {
                        v = v.max((best_pos * 1.35).clamp(0.0, 1.0));
                    }
                }

                if !neg_pts.is_empty() {
                    let mut best_neg = 0.0f32;
                    for (pt, pc) in &neg_pts {
                        let d_sp = (nx - pt.x).hypot(ny - pt.y);
                        let d_col = rgb_dist_sq(c, *pc).sqrt();
                        let affinity = (-(d_sp * d_sp) / 0.040 - (d_col * d_col) / 0.022).exp();
                        best_neg = best_neg.max(affinity);
                    }
                    v = (v * (1.0 - (best_neg * 1.4).clamp(0.0, 1.0))).clamp(0.0, 1.0);
                }

                mask[y * mw + x] = v;
            }
        }
    }

    // Snap fallback edges onto the photo's Oklab luminance/chroma edges
    let refined = guided_filter_oklab_refine(&mask, rgb, mw, mh, 4, 2.5e-4);
    floats_to_alpha(&refined, mw, mh)
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. Clothing Feature Matching (`ClothingFeatureService`)
// ─────────────────────────────────────────────────────────────────────────────

/// Compute the normalized torso ROI directly below a detected `FaceBox`.
pub fn torso_roi_for_face(face: FaceBox) -> FaceBox {
    let cx = face.x + face.w * 0.5;
    let w = (face.w * 2.2).clamp(0.06, 0.75);
    let h = (face.h * 2.4).clamp(0.08, 0.75);
    let x = (cx - w * 0.5).clamp(0.0, (1.0 - w).max(0.0));
    let y = (face.y + face.h * 1.08).clamp(0.0, (1.0 - h).max(0.0));
    FaceBox { x, y, w, h }
}

/// 56-dimensional upper/lower torso color + saturation/luminance + texture clothing descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClothingSignature {
    pub dims: Vec<f32>,
    pub dominant_rgb: [u8; 3],
    pub secondary_rgb: [u8; 3],
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() < 1e-5 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max < 1e-5 { 0.0 } else { d / max };
    (h, s, max)
}

/// Extract a clothing feature signature from the torso region below `face`.
pub fn extract_clothing_signature(rgb: &RgbImage, face: FaceBox) -> ClothingSignature {
    let roi = torso_roi_for_face(face);
    let iw = rgb.width().max(1);
    let ih = rgb.height().max(1);
    let x0 = (roi.x * iw as f32).floor() as u32;
    let y0 = (roi.y * ih as f32).floor() as u32;
    let x1 = ((roi.x + roi.w) * iw as f32).ceil().min(iw as f32) as u32;
    let y1 = ((roi.y + roi.h) * ih as f32).ceil().min(ih as f32) as u32;

    // 2 vertical bands (upper chest + lower jersey/jacket) × (12 hue + 6 sat + 6 val + 4 texture) = 56 dims
    let mut hist = vec![0.0f32; 56];
    let mut color_buckets = vec![(0u32, 0u64, 0u64, 0u64); 64]; // 4×4×4 RGB quantizer

    let ym = y0 + (y1.saturating_sub(y0)) / 2;
    let step_x = ((x1.saturating_sub(x0)) / 32).max(1);
    let step_y = ((y1.saturating_sub(y0)) / 32).max(1);

    let mut y = y0;
    while y < y1 {
        let band = if y < ym { 0 } else { 28 };
        let mut x = x0;
        let mut prev_luma = 0.0f32;
        while x < x1 {
            let p = rgb.get_pixel(x.min(iw - 1), y.min(ih - 1)).0;
            let rf = p[0] as f32 / 255.0;
            let gf = p[1] as f32 / 255.0;
            let bf = p[2] as f32 / 255.0;
            let (h, s, v) = rgb_to_hsv(rf, gf, bf);
            let h_bin = ((h * 12.0).floor() as usize).min(11);
            let s_bin = ((s * 6.0).floor() as usize).min(5);
            let v_bin = ((v * 6.0).floor() as usize).min(5);
            hist[band + h_bin] += if s > 0.12 { 1.0 } else { 0.25 };
            hist[band + 12 + s_bin] += 1.0;
            hist[band + 18 + v_bin] += 1.0;

            let luma = 0.299 * rf + 0.587 * gf + 0.114 * bf;
            let grad = (luma - prev_luma).abs();
            let g_bin = ((grad * 8.0).floor() as usize).min(3);
            hist[band + 24 + g_bin] += 1.0;
            prev_luma = luma;

            let qb = ((p[0] as usize >> 6) << 4) | ((p[1] as usize >> 6) << 2) | (p[2] as usize >> 6);
            color_buckets[qb].0 += 1;
            color_buckets[qb].1 += p[0] as u64;
            color_buckets[qb].2 += p[1] as u64;
            color_buckets[qb].3 += p[2] as u64;

            x += step_x;
        }
        y += step_y;
    }

    // L2 normalize
    let norm = hist.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for v in &mut hist {
            *v /= norm;
        }
    }

    color_buckets.sort_by(|a, b| b.0.cmp(&a.0));
    let bucket_rgb = |idx: usize| -> [u8; 3] {
        let b = color_buckets.get(idx).copied().unwrap_or((0, 0, 0, 0));
        if b.0 == 0 {
            [128, 128, 128]
        } else {
            [
                (b.1 / b.0 as u64) as u8,
                (b.2 / b.0 as u64) as u8,
                (b.3 / b.0 as u64) as u8,
            ]
        }
    };

    ClothingSignature {
        dims: hist,
        dominant_rgb: bucket_rgb(0),
        secondary_rgb: bucket_rgb(1),
    }
}

pub fn clothing_cosine_similarity(a: &ClothingSignature, b: &ClothingSignature) -> f32 {
    if a.dims.len() != b.dims.len() || a.dims.is_empty() {
        return 0.0;
    }
    a.dims
        .iter()
        .zip(b.dims.iter())
        .map(|(x, y)| x * y)
        .sum::<f32>()
        .clamp(0.0, 1.0)
}

/// Suggest named people whose clothing matches `query` above `min_similarity`.
#[allow(dead_code)]
pub fn suggest_clothing_matches(
    query: &ClothingSignature,
    named_signatures: &[(String, ClothingSignature)],
    min_similarity: f32,
) -> Vec<(String, f32)> {
    let mut best_by_name: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
    for (name, sig) in named_signatures {
        let sim = clothing_cosine_similarity(query, sig);
        if sim >= min_similarity {
            best_by_name
                .entry(name.clone())
                .and_modify(|cur| *cur = cur.max(sim))
                .or_insert(sim);
        }
    }
    let mut out: Vec<(String, f32)> = best_by_name.into_iter().collect();
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. Jersey / Bib Number OCR & `FaceJerseyScanConfirmation`
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RosterJerseyMatch {
    pub team_name: String,
    pub player_name: String,
    pub jersey_number: String,
    pub from_active_match: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JerseyScanCandidate {
    pub photo_path: PathBuf,
    pub face_id: crate::face_id::FaceId,
    pub cluster_id: crate::face_id::GroupId,
    pub torso_box: FaceBox,
    pub detected_number: String,
    pub confidence: f32,
    pub suggested_player: Option<RosterJerseyMatch>,
    pub confirmed: bool,
    pub rejected: bool,
}

/// Match a detected jersey/bib number against active Match Setup rosters first, then all TeamStore rosters.
pub fn match_jersey_against_rosters(
    number: &str,
    teams: &[Team],
    match_setup: Option<&MatchSetupConfig>,
) -> Vec<RosterJerseyMatch> {
    let clean = number.trim().trim_start_matches('#');
    if clean.is_empty() {
        return Vec::new();
    }
    let active_team_ids: std::collections::HashSet<&str> = match_setup
        .map(|ms| {
            let mut s = std::collections::HashSet::new();
            if let Some(ref h) = ms.home_team_id {
                s.insert(h.as_str());
            }
            if let Some(ref a) = ms.away_team_id {
                s.insert(a.as_str());
            }
            if let Some(ref e) = ms.event_team_id {
                s.insert(e.as_str());
            }
            s
        })
        .unwrap_or_default();

    let mut out = Vec::new();
    for team in teams {
        let is_active = active_team_ids.contains(team.id.as_str());
        for player in &team.members {
            let pnum = player.number.trim().trim_start_matches('#');
            if !pnum.is_empty() && pnum.eq_ignore_ascii_case(clean) {
                out.push(RosterJerseyMatch {
                    team_name: team.name.clone(),
                    player_name: player.name.clone(),
                    jersey_number: pnum.to_string(),
                    from_active_match: is_active,
                });
            }
        }
    }
    out.sort_by(|a, b| b.from_active_match.cmp(&a.from_active_match));
    out
}

/// Extract numeric jersey/bib text candidates from a raw OCR / VLM string (1–4 digits).
pub fn parse_jersey_digits(raw: &str) -> Option<String> {
    let mut cur = String::new();
    let mut best: Option<String> = None;
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            cur.push(ch);
        } else if !cur.is_empty() {
            if cur.len() <= 4 && best.is_none() {
                best = Some(cur.clone());
            }
            cur.clear();
        }
    }
    if !cur.is_empty() && cur.len() <= 4 && best.is_none() {
        best = Some(cur);
    }
    best
}

/// Fast high-contrast connected-component digit candidate detector inside a torso ROI
/// (estimates whether bold contrasting jersey/bib numerals are present and returns a confidence
/// score; when a local VLM or ONNX OCR model is configured, `detect_jersey_number_for_face`
/// reads the exact digits).
pub fn detect_jersey_contrast_score(rgb: &RgbImage, face: FaceBox) -> f32 {
    let roi = torso_roi_for_face(face);
    let iw = rgb.width().max(1);
    let ih = rgb.height().max(1);
    let x0 = (roi.x * iw as f32).floor() as u32;
    let y0 = (roi.y * ih as f32).floor() as u32;
    let x1 = ((roi.x + roi.w) * iw as f32).ceil().min(iw as f32) as u32;
    let y1 = ((roi.y + roi.h) * ih as f32).ceil().min(ih as f32) as u32;
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    let mut sum_sq = 0.0f32;
    let mut count = 0.0f32;
    let sx = ((x1 - x0) / 24).max(1);
    let sy = ((y1 - y0) / 24).max(1);
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let p = rgb.get_pixel(x.min(iw - 1), y.min(ih - 1)).0;
            let luma = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0;
            sum += luma;
            sum_sq += luma * luma;
            count += 1.0;
            x += sx;
        }
        y += sy;
    }
    if count < 4.0 {
        return 0.0;
    }
    let mean = sum / count;
    let var = (sum_sq / count - mean * mean).max(0.0);
    (var.sqrt() * 2.5).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::TeamMember;

    #[test]
    fn ai_masking_sky_subject_and_point_prompt_removal_work() {
        // Synthetic 64x64 image: bright blue sky on top half, dark green field on bottom half, red subject box in center
        let mut img = RgbImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let rgb = if (24..40).contains(&x) && (24..44).contains(&y) {
                    [220, 30, 30]
                } else if y < 28 {
                    [100, 175, 245]
                } else {
                    [35, 95, 40]
                };
                img.put_pixel(x, y, image::Rgb(rgb));
            }
        }

        let sky = generate_ai_mask(&img, AiMaskTarget::Sky, &[], &[]);
        assert!(sky.sample(0.5, 0.1) > 0.7, "top should be masked as sky");
        assert!(sky.sample(0.5, 0.9) < 0.2, "bottom field should not be sky");

        let subj = generate_ai_mask(&img, AiMaskTarget::Subject, &[], &[]);
        assert!(subj.sample(0.5, 0.5) > 0.5, "center red subject should have strong mask");

        // Point prompt: positive click on red box, right-click negative removal on top sky
        let pts = vec![
            AiMaskPoint { x: 0.5, y: 0.5, positive: true },
            AiMaskPoint { x: 0.5, y: 0.1, positive: false },
        ];
        let pt_mask = generate_ai_mask(&img, AiMaskTarget::PointPrompt, &pts, &[]);
        assert!(pt_mask.sample(0.5, 0.5) > 0.65);
        assert!(pt_mask.sample(0.5, 0.1) < 0.15);
    }

    #[test]
    fn clothing_feature_matching_and_jersey_roster_lookup_work() {
        let mut red_jersey = RgbImage::from_pixel(100, 150, image::Rgb([210, 25, 30]));
        let blue_jersey = RgbImage::from_pixel(100, 150, image::Rgb([25, 55, 210]));
        let face = FaceBox { x: 0.35, y: 0.05, w: 0.3, h: 0.2 };
        let sig_red_a = extract_clothing_signature(&red_jersey, face);
        // Slightly varied lighting on red jersey
        for p in red_jersey.pixels_mut() {
            p.0[0] = 195;
            p.0[1] = 28;
            p.0[2] = 32;
        }
        let sig_red_b = extract_clothing_signature(&red_jersey, face);
        let sig_blue = extract_clothing_signature(&blue_jersey, face);

        let same_sim = clothing_cosine_similarity(&sig_red_a, &sig_red_b);
        let diff_sim = clothing_cosine_similarity(&sig_red_a, &sig_blue);
        assert!(same_sim > 0.85, "same jersey color should score high: {same_sim}");
        assert!(same_sim > diff_sim + 0.15, "same={same_sim} should beat diff={diff_sim}");

        // Roster jersey match prioritizes active Match Setup team
        let t1 = Team {
            id: "home".into(),
            name: "Norway".into(),
            members: vec![TeamMember {
                number: "9".into(),
                name: "Erling Haaland".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let t2 = Team {
            id: "other".into(),
            name: "Other FC".into(),
            members: vec![TeamMember {
                number: "9".into(),
                name: "Other Striker".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let ms = MatchSetupConfig {
            home_team_id: Some("home".into()),
            ..Default::default()
        };
        let matches = match_jersey_against_rosters("#9", &[t2, t1], Some(&ms));
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].player_name, "Erling Haaland");
        assert!(matches[0].from_active_match);
        assert_eq!(parse_jersey_digits("Bib #42 (home)"), Some("42".to_string()));
    }

    #[test]
    fn oklab_guided_filter_sharpens_edge_step_at_guide_boundary() {
        let w = 64usize;
        let h = 64usize;
        // Guide image: dark left half (x < 32), bright right half (x >= 32)
        let mut guide_rgb = vec![0u8; w * h * 3];
        // Blurry coarse mask: linear ramp from 0 to 1 across x in 24..40
        let mut coarse = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                let col = if x < 32 { [20u8, 25, 30] } else { [235u8, 240, 245] };
                guide_rgb[idx * 3] = col[0];
                guide_rgb[idx * 3 + 1] = col[1];
                guide_rgb[idx * 3 + 2] = col[2];

                coarse[idx] = ((x as f32 - 24.0) / 16.0).clamp(0.0, 1.0);
            }
        }
        let refined = guided_filter_oklab_refine_rgb(&coarse, &guide_rgb, w, h, 10, 1.5e-4);
        let row = 32 * w;
        let coarse_jump = coarse[row + 32] - coarse[row + 31];
        let refined_jump = refined[row + 32] - refined[row + 31];
        assert!(
            refined_jump > coarse_jump * 5.0 && refined_jump > 0.5,
            "Oklab Guided Filter should snap the mask step tightly onto the guide edge: coarse_jump={coarse_jump}, refined_jump={refined_jump}"
        );
        assert!(refined[row + 31] < 0.25, "left of edge should snap low: {}", refined[row + 31]);
        assert!(refined[row + 32] > 0.75, "right of edge should snap high: {}", refined[row + 32]);
    }

    #[test]
    fn fast_subsampled_guided_filter_snaps_full_resolution_edges_above_128px() {
        // Mirrors SwiftUI `fastSubsampledGuidedFilterSnapsToEdge` (PR #166).
        let (width, height) = (160usize, 96usize);
        let mut guide_rgb = vec![0u8; width * height * 3];
        let mut coarse = vec![0.0f32; width * height];
        for y in 0..height {
            for x in 0..width {
                let idx = y * width + x;
                let col = if x < 80 { [110u8, 180, 245] } else { [30u8, 45, 25] };
                guide_rgb[idx * 3..idx * 3 + 3].copy_from_slice(&col);
                coarse[idx] = ((92.0 - x as f32) / 24.0).clamp(0.0, 1.0);
            }
        }
        let refined = guided_filter_oklab_refine_rgb(&coarse, &guide_rgb, width, height, 8, 1.5e-4);
        let row = 48 * width;
        assert!(
            refined[row + 79] - refined[row + 80] > (coarse[row + 79] - coarse[row + 80]) * 6.0,
            "edge should sharpen: {} vs {}",
            refined[row + 79] - refined[row + 80],
            coarse[row + 79] - coarse[row + 80]
        );
        assert!(refined[row + 76] > coarse[row + 76] + 0.08);
        assert!(refined[row + 84] < coarse[row + 84] - 0.07);
    }

    #[test]
    fn cached_oklab_guide_is_keyed_by_guide_contents() {
        let (w, h) = (40usize, 24usize);
        let mut guide_a = vec![0u8; w * h * 3];
        let mut guide_b = vec![0u8; w * h * 3];
        let mut mask = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                let a = if x < 20 { [15u8, 15, 15] } else { [240u8, 240, 240] };
                let b = if x < 10 { [15u8, 15, 15] } else { [240u8, 240, 240] };
                guide_a[idx * 3..idx * 3 + 3].copy_from_slice(&a);
                guide_b[idx * 3..idx * 3 + 3].copy_from_slice(&b);
                mask[idx] = ((x as f32 - 12.0) / 16.0).clamp(0.0, 1.0);
            }
        }
        let first_a = guided_filter_oklab_refine_rgb(&mask, &guide_a, w, h, 4, 2e-4);
        let first_b = guided_filter_oklab_refine_rgb(&mask, &guide_b, w, h, 4, 2e-4);
        let again_a = guided_filter_oklab_refine_rgb(&mask, &guide_a, w, h, 4, 2e-4);
        assert_eq!(first_a, again_a, "cached guide must reproduce the uncached result");
        assert_ne!(first_a, first_b, "a different photo must not reuse the cached guide");
    }

    #[test]
    fn skyseg_normalization_rejects_sky_free_and_normalizes_valid_maps() {
        let side = 16usize;
        let sky_free = vec![0.12f32; side * side];
        assert!(
            normalize_sky_score_map(&sky_free, side).is_none(),
            "peak below 0.35 must be rejected as sky-free"
        );

        let mut valid = vec![0.02f32; side * side];
        for i in 0..(side * 4) {
            valid[i] = 0.82;
        }
        let norm = normalize_sky_score_map(&valid, side).expect("valid sky map");
        assert!((norm[0] - 1.0).abs() < 1e-4);
        assert!(norm[side * side - 1] < 0.05);
    }

    #[test]
    fn sam2_cleanup_keeps_box_only_islands_and_fills_small_holes() {
        let side = SAM2_LOW_RES_SIDE;
        let mut logits = vec![-3.0f32; side * side];

        // Primary island inside box (40..100, 40..100) with a small enclosed 4x4 hole at (65..69)
        for y in 40..100 {
            for x in 40..100 {
                logits[y * side + x] = 3.0;
            }
        }
        for y in 65..69 {
            for x in 65..69 {
                logits[y * side + x] = -3.0;
            }
        }
        // Stray unprompted island far away at (180..210, 180..210)
        for y in 180..210 {
            for x in 180..210 {
                logits[y * side + x] = 3.0;
            }
        }

        let prompt_box = AiMaskPromptBox::new(35.0 / 256.0, 35.0 / 256.0, 70.0 / 256.0, 70.0 / 256.0)
            .expect("valid box");
        let cleaned = sam2_clean_logits(&logits, &[], Some(prompt_box));

        assert!(cleaned[50 * side + 50] > 0.5, "boxed island should survive");
        assert!(
            cleaned[67 * side + 67] > 0.5,
            "small enclosed hole inside kept island should be filled"
        );
        assert!(
            cleaned[195 * side + 195] <= -SAM2_SETTLED_LOGIT,
            "stray unprompted island outside box should be removed"
        );
    }

    #[test]
    fn sam2_prediction_candidate_sizes_and_combine_step_work() {
        let make = |positive_count: usize, score: f32| {
            let mut logits = vec![-1.0f32; 16];
            for v in logits.iter_mut().take(positive_count) {
                *v = 1.0;
            }
            Sam2LowResolutionMask { logits, score }
        };
        let pred = Sam2Prediction::from_unsorted(vec![
            make(12, 0.2), // huge but implausible (< 0.5 * 0.9)
            make(8, 0.9),  // best
            make(3, 0.7),  // plausible small
        ]);
        assert_eq!(pred.candidate(AiMaskSelectionSize::Auto).unwrap().area(), 8);
        assert_eq!(pred.candidate(AiMaskSelectionSize::Small).unwrap().area(), 3);
        assert_eq!(pred.candidate(AiMaskSelectionSize::Large).unwrap().area(), 8);

        let a = vec![-1.0, 2.0, 0.5];
        let b = vec![1.5, -0.5, 0.2];
        assert_eq!(combine_sam_step(&a, &b, true), vec![1.5, 2.0, 0.5]);
        assert_eq!(combine_sam_step(&a, &b, false), vec![-1.0, -0.5, 0.2]);
    }

    #[test]
    fn xmp_prompt_box_and_points_roundtrip_and_alpha_serde_compat() {
        let box_in = AiMaskPromptBox::new(0.125, 0.25, 0.5, 0.375).unwrap();
        let encoded_box = box_in.encode_xmp();
        assert_eq!(encoded_box, "0.125000,0.250000,0.500000,0.375000");
        let decoded_box = AiMaskPromptBox::decode_xmp(&encoded_box).unwrap();
        assert!((decoded_box.x - box_in.x).abs() < 1e-5);
        assert!((decoded_box.width - box_in.width).abs() < 1e-5);
        assert!(AiMaskPromptBox::decode_xmp("0.5,0.5,0.0,0.2").is_none());

        let pts = vec![
            AiMaskPoint { x: 0.25, y: 0.5, positive: true },
            AiMaskPoint { x: 0.75, y: 0.125, positive: false },
        ];
        let encoded_pts = AiMaskPoint::encode_xmp_list(&pts);
        assert_eq!(encoded_pts, "+0.250000,0.500000;-0.750000,0.125000");
        let decoded_pts = AiMaskPoint::decode_xmp_list(&encoded_pts);
        assert_eq!(decoded_pts.len(), 2);
        assert!(decoded_pts[0].positive);
        assert!(!decoded_pts[1].positive);

        for t in [
            AiMaskTarget::Subject,
            AiMaskTarget::Background,
            AiMaskTarget::Sky,
            AiMaskTarget::Object,
            AiMaskTarget::Person,
        ] {
            assert_eq!(AiMaskTarget::from_xmp_code(t.xmp_code()), Some(t));
        }
        for sz in AiMaskSelectionSize::ALL {
            assert_eq!(AiMaskSelectionSize::from_xmp_code(sz.xmp_code()), Some(sz));
        }

        // Compact zlib+base64 round-trip AND legacy JSON array deserialization compatibility
        let alpha = AiMaskAlpha {
            width: 4,
            height: 2,
            alpha_u8: vec![0, 64, 128, 255, 255, 128, 64, 0],
        };
        let json = serde_json::to_string(&alpha).unwrap();
        assert!(json.contains("\"z:"), "serialized alpha should use compact zlib+base64");
        let rt: AiMaskAlpha = serde_json::from_str(&json).unwrap();
        assert_eq!(rt, alpha);

        let legacy_json = r#"{"width":4,"height":2,"alpha_u8":[0,64,128,255,255,128,64,0]}"#;
        let legacy: AiMaskAlpha = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy, alpha);
    }

    #[test]
    fn pinned_ai_mask_onnx_sha256_digests_are_valid_and_unique() {
        let mut seen = std::collections::HashSet::new();
        let mut total_artifacts = 0usize;
        for spec in AI_MASK_MODEL_SPECS {
            assert!(!spec.artifacts.is_empty());
            assert_eq!(spec.revision.len(), 40);
            for art in spec.artifacts {
                total_artifacts += 1;
                assert!(art.byte_count > 1_000_000);
                assert!(art.download_url.contains(spec.revision));
                assert_eq!(art.sha256.len(), 64);
                assert!(art.sha256.chars().all(|c| c.is_ascii_hexdigit()));
                assert!(seen.insert(art.sha256), "duplicate SHA-256 pin for {}", art.filename);
            }
        }
        assert_eq!(total_artifacts, 4);
    }

    #[test]
    fn background_and_drag_box_and_matte_refinement_work() {
        let mut img = RgbImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let rgb = if (20..44).contains(&x) && (20..44).contains(&y) {
                    [230, 40, 40]
                } else {
                    [30, 80, 45]
                };
                img.put_pixel(x, y, image::Rgb(rgb));
            }
        }
        let subj = generate_ai_mask_with_options(
            &img,
            AiMaskTarget::Subject,
            &[],
            None,
            AiMaskSelectionSize::Auto,
            &[],
        );
        let bg = generate_ai_mask_with_options(
            &img,
            AiMaskTarget::Background,
            &[],
            None,
            AiMaskSelectionSize::Auto,
            &[],
        );
        assert!(subj.alpha.sample(0.5, 0.5) > 0.6);
        assert!(bg.alpha.sample(0.5, 0.5) < 0.4);
        assert!(bg.alpha.sample(0.08, 0.08) > 0.6);

        let box_prompt = AiMaskPromptBox::from_corners((0.28, 0.28), (0.72, 0.72)).unwrap();
        let boxed = generate_ai_mask_with_options(
            &img,
            AiMaskTarget::Object,
            &[],
            Some(box_prompt),
            AiMaskSelectionSize::Auto,
            &[],
        );
        assert!(boxed.alpha.sample(0.5, 0.5) > 0.55);
        assert!(boxed.alpha.sample(0.05, 0.05) < 0.15);

        let mut matte = vec![0.1, 0.5, 0.9, 0.5];
        apply_ai_matte_refinement(&mut matte, 2, 2, 0.2, 0.8, 0.0);
        assert!((matte[0] - 0.0).abs() < 1e-4);
        assert!((matte[1] - 0.5).abs() < 1e-4);
        assert!((matte[2] - 1.0).abs() < 1e-4);
    }
}
