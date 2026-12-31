use crate::ingest::sha256_file;
use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use image::RgbImage;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::TensorRef;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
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
    /// Exact pinned size in bytes (Hugging Face `x-linked-size` for the pinned revision). Drives
    /// live download progress and a cheap size check before the SHA-256 pass.
    pub byte_count: u64,
}

pub const SCRFD_10G_SPEC: FaceModelSpec = FaceModelSpec {
    kind: FaceModelKind::Scrfd10gDetector,
    display_name: "SCRFD-10G Face Detector (5-pt Landmarks)",
    filename: "scrfd_10g_bnkps.onnx",
    download_url: "https://huggingface.co/fal/AuraFace-v1/resolve/af6d057c9b0ec4071d4c49c80e3539258798b609/scrfd_10g_bnkps.onnx",
    sha256: "5838f7fe053675b1c7a08b633df49e7af5495cee0493c7dcf6697200b85b5b91",
    approx_mb: 17,
    byte_count: 16_923_827,
};

pub const AURAFACE_SPEC: FaceModelSpec = FaceModelSpec {
    kind: FaceModelKind::AuraFaceRecognizer,
    display_name: "AuraFace-v1 Face Recognition (512-d ArcFace)",
    filename: "glintr100.onnx",
    download_url: "https://huggingface.co/fal/AuraFace-v1/resolve/af6d057c9b0ec4071d4c49c80e3539258798b609/glintr100.onnx",
    sha256: "a7933ea5330113b01c9b60351d8f4c33003f145d8470ac5f0e52ee2effe25c60",
    approx_mb: 261,
    byte_count: 260_694_151,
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

/// Whether this platform uses the SCRFD-10G detector at all. macOS finds faces with Apple
/// Vision, as SwiftUI does. Elsewhere SCRFD is downloaded only when the user asks: its weights
/// come from InsightFace, whose pretrained models are licensed for non-commercial research.
pub const SCRFD_SUPPORTED: bool = cfg!(not(target_os = "macos"));

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NeuralFaceStatus {
    pub scrfd_installed: bool,
    /// `glintr100.onnx` is downloaded.
    pub auraface_installed: bool,
    /// SwiftUI's Core ML AuraFace (`AuraFaceR100.mlmodelc`) is available (macOS only).
    pub auraface_coreml: bool,
}

impl NeuralFaceStatus {
    pub fn probe() -> Self {
        Self {
            scrfd_installed: is_model_installed(&SCRFD_10G_SPEC),
            auraface_installed: is_model_installed(&AURAFACE_SPEC),
            auraface_coreml: crate::coreml_auraface::locate().is_some(),
        }
    }

    /// AuraFace can embed faces, from the ONNX download or SwiftUI's Core ML model.
    pub fn auraface_ready(self) -> bool {
        self.auraface_installed || self.auraface_coreml
    }

    /// The neural detector is available: always on macOS (Apple Vision), else SCRFD-10G.
    pub fn detector_ready(self) -> bool {
        !SCRFD_SUPPORTED || self.scrfd_installed
    }

    /// Everything the neural pipeline needs (detector + AuraFace recognizer) is present.
    pub fn all_installed(self) -> bool {
        self.detector_ready() && self.auraface_ready()
    }

    /// Specs that still need downloading, in download order (small detector first). This is
    /// what an explicit Download fetches, so it includes SCRFD-10G where it is supported.
    pub fn missing_specs(self) -> Vec<FaceModelSpec> {
        let mut specs = Vec::with_capacity(2);
        if !self.detector_ready() {
            specs.push(SCRFD_10G_SPEC);
        }
        if !self.auraface_ready() {
            specs.push(AURAFACE_SPEC);
        }
        specs
    }

    /// What launch may download unasked: AuraFace only. SCRFD-10G always needs a click.
    pub fn auto_download_specs(self) -> Vec<FaceModelSpec> {
        if self.auraface_ready() { Vec::new() } else { vec![AURAFACE_SPEC] }
    }

    /// Human summary of what is missing, e.g. "AuraFace + SCRFD-10G (~278 MB)".
    pub fn missing_summary(self) -> String {
        format!("{} (~{} MB)", self.missing_names(), self.missing_mb())
    }

    /// "AuraFace + SCRFD-10G", "AuraFace" or "SCRFD-10G" (AuraFace when nothing is missing).
    fn missing_names(self) -> String {
        match (self.auraface_ready(), self.detector_ready()) {
            (false, false) => "AuraFace + SCRFD-10G".to_string(),
            (true, false) => "SCRFD-10G".to_string(),
            _ => "AuraFace".to_string(),
        }
    }

    fn missing_mb(self) -> u32 {
        if self.all_installed() {
            return AURAFACE_SPEC.approx_mb;
        }
        self.missing_specs().iter().map(|s| s.approx_mb).sum()
    }

    /// Noun phrase for banner copy plus whether it is plural.
    fn missing_noun(self) -> (&'static str, bool) {
        match (self.auraface_ready(), self.detector_ready()) {
            (false, false) => (tr!("AuraFace + SCRFD-10G face recognition models"), true),
            (true, false) => (tr!("SCRFD-10G face detection model"), false),
            _ => (tr!("AuraFace face recognition model"), false),
        }
    }

    pub fn detector_label(self) -> &'static str {
        if !SCRFD_SUPPORTED {
            tr!("Apple Vision (Native)")
        } else if self.scrfd_installed {
            tr!("SCRFD-10G (ONNX Neural + 5-pt Landmarks)")
        } else {
            tr!("Heuristic Fallback (Download SCRFD-10G for neural accuracy)")
        }
    }

    pub fn recognizer_label(self) -> &'static str {
        if self.auraface_coreml {
            tr!("AuraFace-v1 (512-d ArcFace, Core ML model from Aagedal Photo Agent)")
        } else if self.auraface_installed {
            tr!("AuraFace-v1 (512-d ArcFace ONNX)")
        } else {
            tr!("Legacy 64-d Appearance (Download AuraFace-v1 for identity matching)")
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
        return Err(anyhow!(tr!(
            "SHA-256 verification failed for %@: expected %@, got %@",
            path.display(),
            expected_hex,
            actual_hex
        )));
    }
    Ok(())
}

/// Why a pinned face model download failed, so the UI can tell "offline" apart from
/// "verification failed" (mirrors SwiftUI `FaceRecognitionModelAvailability.offline` /
/// `.verificationFailed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceModelDownloadFailure {
    /// curl could not resolve or reach the host, or the transfer stalled / dropped.
    Offline,
    /// The file arrived but its size or SHA-256 digest does not match the pinned manifest.
    VerificationFailed,
    /// The user (or app shutdown) cancelled the transfer.
    Cancelled,
    /// Anything else: HTTP errors, disk I/O, missing `curl`, …
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceModelDownloadError {
    pub kind: FaceModelDownloadFailure,
    pub message: String,
}

impl FaceModelDownloadError {
    pub fn new(kind: FaceModelDownloadFailure, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn cancelled() -> Self {
        Self::new(
            FaceModelDownloadFailure::Cancelled,
            tr!("Model download cancelled"),
        )
    }
}

impl std::fmt::Display for FaceModelDownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FaceModelDownloadError {}

/// Classify a failed `curl` exit code. SwiftUI treats `URLError` not-connected, connection-lost,
/// cannot-find-host, cannot-connect-host and timed-out as offline; these are curl's equivalents:
/// 5/6 couldn't resolve proxy/host, 7 couldn't connect, 28 timed out or stalled (see
/// `--speed-limit`), 55/56 send/receive failure (connection dropped mid-transfer).
pub fn classify_curl_exit_code(code: Option<i32>) -> FaceModelDownloadFailure {
    match code {
        Some(5 | 6 | 7 | 28 | 55 | 56) => FaceModelDownloadFailure::Offline,
        _ => FaceModelDownloadFailure::Other,
    }
}

/// Download a pinned Apache-2.0 ONNX model into a sibling temp file, verify its exact size and
/// SHA-256 digest, and atomically rename into `models_dir()`. Cancellable via `cancel`.
/// `on_bytes` receives the number of bytes on disk for this model while curl runs (polled from the
/// temp file size), then `spec.byte_count` once the file is in place.
pub fn download_and_verify_model(
    spec: &FaceModelSpec,
    cancel: &AtomicBool,
    on_bytes: impl Fn(u64),
) -> Result<PathBuf, FaceModelDownloadError> {
    download_and_verify_model_into(&models_dir(), spec, cancel, on_bytes)
}

fn download_and_verify_model_into(
    dir: &Path,
    spec: &FaceModelSpec,
    cancel: &AtomicBool,
    on_bytes: impl Fn(u64),
) -> Result<PathBuf, FaceModelDownloadError> {
    use FaceModelDownloadFailure::{Other, VerificationFailed};

    if cancel.load(Ordering::Relaxed) {
        return Err(FaceModelDownloadError::cancelled());
    }
    std::fs::create_dir_all(dir).map_err(|err| {
        FaceModelDownloadError::new(
            Other,
            tr!("Could not create models directory %@: %@", dir.display(), err),
        )
    })?;
    remove_stale_partial_downloads(dir);
    let final_path = dir.join(spec.filename);

    // If already installed and hash-verified, skip download
    if final_path.is_file() && verify_model_sha256(&final_path, spec.sha256).is_ok() {
        on_bytes(spec.byte_count);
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

    // Background launch downloads can be slow; abort on a stalled transfer (< 1 KB/s for 60 s,
    // reported as exit 28 → offline) rather than on a fixed wall-clock budget.
    let mut cmd = Command::new("curl");
    cmd.arg("--location")
        .arg("--fail")
        .arg("--silent")
        .arg("--show-error")
        .arg("--connect-timeout")
        .arg("20")
        .arg("--speed-limit")
        .arg("1024")
        .arg("--speed-time")
        .arg("60")
        .arg("--max-time")
        .arg("7200")
        .arg("-o")
        .arg(&tmp_path)
        .arg(spec.download_url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|err| {
        FaceModelDownloadError::new(Other, format!("Failed to invoke `curl`: {err}"))
    })?;
    // Counted until return; every exit path has reaped curl and removed the partial file by then.
    let _active = ActiveDownloadGuard::new();
    let output = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&tmp_path);
            return Err(FaceModelDownloadError::cancelled());
        }
        match child.try_wait() {
            Ok(Some(_)) => {
                break child.wait_with_output().map_err(|err| {
                    let _ = std::fs::remove_file(&tmp_path);
                    FaceModelDownloadError::new(Other, format!("Failed to wait for `curl`: {err}"))
                })?;
            }
            Ok(None) => {
                if let Ok(meta) = std::fs::metadata(&tmp_path) {
                    on_bytes(meta.len());
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            Err(err) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(FaceModelDownloadError::new(
                    Other,
                    format!("Failed to poll `curl`: {err}"),
                ));
            }
        }
    };

    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(FaceModelDownloadError::new(
            classify_curl_exit_code(output.status.code()),
            tr!(
                "Failed to download %@: %@",
                spec.filename,
                if stderr.is_empty() {
                    format!("curl exit {}", output.status)
                } else {
                    stderr
                }
            ),
        ));
    }

    let downloaded = std::fs::metadata(&tmp_path).map(|m| m.len()).unwrap_or(0);
    on_bytes(downloaded);
    if spec.byte_count > 0 && downloaded != spec.byte_count {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(FaceModelDownloadError::new(
            VerificationFailed,
            tr!(
                "%@ could not be verified: downloaded %lld bytes, expected %lld",
                spec.filename,
                downloaded,
                spec.byte_count
            ),
        ));
    }

    if let Err(err) = verify_model_sha256(&tmp_path, spec.sha256) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(FaceModelDownloadError::new(
            VerificationFailed,
            err.to_string(),
        ));
    }

    std::fs::rename(&tmp_path, &final_path).map_err(|err| {
        let _ = std::fs::remove_file(&tmp_path);
        FaceModelDownloadError::new(
            Other,
            tr!(
                "Could not install verified model %@ -> %@: %@",
                tmp_path.display(),
                final_path.display(),
                err
            ),
        )
    })?;

    reload_cached_session(spec.kind);
    Ok(final_path)
}

/// Number of curl transfers currently running (see [`cancel_face_model_downloads_and_wait`]).
static ACTIVE_DOWNLOADS: AtomicUsize = AtomicUsize::new(0);

struct ActiveDownloadGuard;

impl ActiveDownloadGuard {
    fn new() -> Self {
        ACTIVE_DOWNLOADS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ActiveDownloadGuard {
    fn drop(&mut self) {
        ACTIVE_DOWNLOADS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// On quit: ask running downloads to stop and briefly wait until each has killed its `curl`
/// child and deleted its partial file, so a launch-time background download doesn't leave an
/// orphaned transfer and a multi-hundred-MB temp file behind.
pub fn cancel_face_model_downloads_and_wait(cancel: &AtomicBool, timeout: std::time::Duration) {
    cancel.store(true, Ordering::Relaxed);
    let deadline = std::time::Instant::now() + timeout;
    while ACTIVE_DOWNLOADS.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Delete model downloads (`.<file>.download_<pid>_<nanos>.tmp`, face and AI mask models alike)
/// left in `dir` by a crashed or force-quit session. A file is stale when the process that
/// started it is gone, or when it has sat idle for 5 minutes: active transfers keep touching
/// their file and stall out after 60 s. Runs at launch and before each download.
pub fn remove_stale_partial_downloads(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = partial_download_pid(&name.to_string_lossy()) else {
            continue;
        };
        let owner_gone = pid != std::process::id() && !process_is_alive(pid);
        let idle = || {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age >= std::time::Duration::from_secs(300))
        };
        if owner_gone || idle() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The process id in a partial download's name, `None` for any other file.
fn partial_download_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix('.')?.strip_suffix(".tmp")?;
    let (_, ids) = rest.rsplit_once(".download_")?;
    let (pid, nanos) = ids.split_once('_')?;
    nanos.parse::<u128>().ok()?;
    pid.parse().ok()
}

#[cfg(unix)]
fn process_is_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks that the process exists; nothing is delivered.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Without a cheap liveness check, only the idle rule applies.
#[cfg(not(unix))]
fn process_is_alive(_pid: u32) -> bool {
    true
}

// -----------------------------------------------------------------------------
// Download Progress & Launch Auto-Download State (SwiftUI PR #170)
// -----------------------------------------------------------------------------

/// Overall progress at or above which the UI says "Preparing…" instead of a percentage: every
/// byte is in and only SHA-256 verification + ONNX Runtime session warm-up remain. Matches the
/// SwiftUI 0.95 download/compile split.
pub const FACE_MODEL_PREPARING_THRESHOLD: f32 = 0.95;

/// Map transferred bytes onto the `0.0..=0.95` download share of overall progress.
pub fn face_model_download_fraction(transferred: u64, total: u64) -> f32 {
    if total == 0 {
        return FACE_MODEL_PREPARING_THRESHOLD;
    }
    let ratio = transferred.min(total) as f64 / total as f64;
    (ratio * f64::from(FACE_MODEL_PREPARING_THRESHOLD)) as f32
}

pub fn face_model_progress_is_preparing(progress: f32) -> bool {
    progress.clamp(0.0, 1.0) >= FACE_MODEL_PREPARING_THRESHOLD
}

/// Truncated whole percent, like SwiftUI's `Int(clamped * 100)`.
pub fn face_model_progress_percent(progress: f32) -> u32 {
    (progress.clamp(0.0, 1.0) * 100.0) as u32
}

/// Short label for the sidebar strip and the collapsed face bar.
pub fn face_model_progress_label(progress: f32) -> String {
    if face_model_progress_is_preparing(progress) {
        tr!("Preparing face model…").to_string()
    } else {
        tr!("Downloading face model (%lld%%)", face_model_progress_percent(progress))
    }
}

/// Lock-free byte counters shared between the background download thread and the UI timer.
#[derive(Debug, Default)]
pub struct FaceModelTransferProgress {
    total_bytes: u64,
    finished_bytes: AtomicU64,
    current_bytes: AtomicU64,
}

impl FaceModelTransferProgress {
    pub fn new(specs: &[FaceModelSpec]) -> Self {
        Self {
            total_bytes: specs.iter().map(|s| s.byte_count).sum(),
            ..Self::default()
        }
    }

    pub fn report_current(&self, bytes: u64) {
        self.current_bytes.store(bytes, Ordering::Relaxed);
    }

    pub fn finish_model(&self, spec: &FaceModelSpec) {
        // Reset the in-flight counter first so a concurrent reader can only under-report.
        self.current_bytes.store(0, Ordering::Relaxed);
        self.finished_bytes
            .fetch_add(spec.byte_count, Ordering::Relaxed);
    }

    pub fn fraction(&self) -> f32 {
        let done = self
            .finished_bytes
            .load(Ordering::Relaxed)
            .saturating_add(self.current_bytes.load(Ordering::Relaxed));
        face_model_download_fraction(done, self.total_bytes)
    }
}

/// What the face UI should present for the neural face models (SwiftUI
/// `FaceRecognitionModelAvailability`, minus the Core ML specific cases).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FaceModelAvailability {
    Ready,
    NotInstalled,
    Downloading(f32),
    Offline,
    VerificationFailed,
    /// Download failed for another reason (HTTP error, disk, missing curl…).
    Failed,
}

impl FaceModelAvailability {
    pub fn is_available(self) -> bool {
        matches!(self, Self::Ready)
    }
}

/// Neural face model install + download state owned by the main window. Pure (no I/O) so the
/// launch policy and transitions are unit-testable.
#[derive(Debug, Clone, Default)]
pub struct FaceModelDownloadState {
    /// Cached install probe; refresh after downloads/removals instead of stat-ing every frame.
    pub installed: NeuralFaceStatus,
    /// Overall `0.0..=1.0` progress while a batch runs.
    progress: Option<f32>,
    /// Classified failure from the last batch (cleared on success or a new attempt).
    pub last_error: Option<FaceModelDownloadError>,
    /// Persisted opt-out (SwiftUI `auraFaceUserRemoved`): the user removed a model in Settings or
    /// cancelled a download, so launch must not fetch it again until they download manually.
    pub user_removed: bool,
    /// Bumped per batch so a stale progress timer stops touching a newer batch.
    generation: u64,
}

impl FaceModelDownloadState {
    pub fn new(installed: NeuralFaceStatus, user_removed: bool) -> Self {
        Self {
            installed,
            user_removed,
            ..Self::default()
        }
    }

    pub fn is_downloading(&self) -> bool {
        self.progress.is_some()
    }

    pub fn progress(&self) -> Option<f32> {
        self.progress
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn availability(&self) -> FaceModelAvailability {
        if let Some(progress) = self.progress {
            return FaceModelAvailability::Downloading(progress);
        }
        if self.installed.all_installed() {
            return FaceModelAvailability::Ready;
        }
        match self.last_error.as_ref().map(|e| e.kind) {
            Some(FaceModelDownloadFailure::Offline) => FaceModelAvailability::Offline,
            Some(FaceModelDownloadFailure::VerificationFailed) => {
                FaceModelAvailability::VerificationFailed
            }
            Some(FaceModelDownloadFailure::Other) => FaceModelAvailability::Failed,
            Some(FaceModelDownloadFailure::Cancelled) | None => FaceModelAvailability::NotInstalled,
        }
    }

    /// Launch policy: fetch whatever is missing in the background unless the user opted out,
    /// a batch is already running, or both models are installed.
    pub fn should_auto_download(&self) -> bool {
        !self.user_removed && !self.is_downloading() && !self.installed.auto_download_specs().is_empty()
    }

    /// Start a batch and return its generation. A manual download clears the opt-out flag.
    pub fn begin(&mut self, user_initiated: bool) -> u64 {
        if user_initiated {
            self.user_removed = false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.progress = Some(0.0);
        self.last_error = None;
        self.generation
    }

    /// Apply a polled progress fraction. Progress never moves backwards; returns `true` when
    /// the visible value changed enough (≥ 1 %, or crossing into "Preparing") to repaint.
    pub fn update_progress(&mut self, fraction: f32) -> bool {
        let Some(previous) = self.progress else {
            return false;
        };
        let next = fraction.clamp(0.0, 1.0).max(previous);
        let crossed_preparing =
            !face_model_progress_is_preparing(previous) && face_model_progress_is_preparing(next);
        if crossed_preparing || next - previous >= 0.01 || (next >= 1.0 && previous < 1.0) {
            self.progress = Some(next);
            return true;
        }
        false
    }

    /// Finish a batch with a fresh install probe. Cancelling counts as declining, so launch
    /// won't silently restart the download.
    pub fn finish(
        &mut self,
        installed: NeuralFaceStatus,
        result: Result<(), FaceModelDownloadError>,
    ) {
        self.progress = None;
        self.installed = installed;
        self.last_error = match result {
            Ok(()) => None,
            Err(err) if err.kind == FaceModelDownloadFailure::Cancelled => {
                self.user_removed = true;
                None
            }
            Err(err) => Some(err),
        };
    }

    /// The user removed a model in Settings: remember it so launch won't re-download.
    pub fn record_user_removal(&mut self, installed: NeuralFaceStatus) {
        self.user_removed = true;
        self.installed = installed;
        self.last_error = None;
    }

    /// Face bar notice title for missing / offline / failed states.
    pub fn missing_title(&self) -> &'static str {
        match self.availability() {
            FaceModelAvailability::Offline => tr!("Face recognition model not downloaded (offline)"),
            FaceModelAvailability::VerificationFailed | FaceModelAvailability::Failed => {
                tr!("Face recognition model download failed")
            }
            _ => tr!("Face recognition model isn't downloaded yet"),
        }
    }

    /// Face bar notice subtitle for missing / offline / failed states.
    pub fn missing_subtitle(&self) -> String {
        let what = self.installed.missing_summary();
        match self.availability() {
            FaceModelAvailability::Offline => {
                tr!("Connect to the internet to download %@ for accurate face matching.", what)
            }
            FaceModelAvailability::VerificationFailed => self
                .last_error
                .as_ref()
                .map(|e| e.message.clone())
                .unwrap_or_else(|| {
                    tr!("The downloaded AuraFace model could not be verified.").to_string()
                }),
            FaceModelAvailability::Failed => self
                .last_error
                .as_ref()
                .map(|e| e.message.clone())
                .unwrap_or_else(|| tr!("The AuraFace model could not be downloaded.").to_string()),
            _ => tr!("Download %@ from Hugging Face to scan and match faces accurately on this computer.", what),
        }
    }

    /// Full-width banner copy in the expanded Face Groups view.
    pub fn expanded_message(&self) -> String {
        let (noun, plural) = self.installed.missing_noun();
        let mb = self.installed.missing_mb();
        match self.availability() {
            FaceModelAvailability::Downloading(progress) => {
                if face_model_progress_is_preparing(progress) {
                    tr!("Preparing the %@ on this computer…", noun)
                } else {
                    tr!(
                        "Downloading the %@ (%lld%%) — neural face matching will be ready automatically once complete.",
                        noun,
                        face_model_progress_percent(progress)
                    )
                }
            }
            FaceModelAvailability::Offline if plural => tr!(
                "The %@ aren't downloaded yet and you appear to be offline. Connect to the internet to download them (~%lld MB) for face scanning.",
                noun,
                mb
            ),
            FaceModelAvailability::Offline => tr!(
                "The %@ isn't downloaded yet and you appear to be offline. Connect to the internet to download it (~%lld MB) for face scanning.",
                noun,
                mb
            ),
            FaceModelAvailability::VerificationFailed => match &self.last_error {
                Some(err) => err.message.clone(),
                None => tr!("The %@ could not be verified and was not installed.", noun),
            },
            FaceModelAvailability::Failed => match &self.last_error {
                Some(err) => tr!("The %@ could not be downloaded: %@", noun, err.message),
                None => tr!("The %@ could not be downloaded.", noun),
            },
            _ if plural => tr!(
                "The %@ aren't downloaded yet. Download them (~%lld MB from Hugging Face) to scan and match faces on this computer.",
                noun,
                mb
            ),
            _ => tr!(
                "The %@ isn't downloaded yet. Download it (~%lld MB from Hugging Face) to scan and match faces on this computer.",
                noun,
                mb
            ),
        }
    }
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

pub(crate) fn ort_environment() -> Result<&'static Environment> {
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

pub(crate) fn build_ort_session(path: &Path) -> Result<Session> {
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

/// Run SCRFD-10G neural face detection on an already-converted `RgbImage` if the model is installed.
/// Returns `Some(detections)` when SCRFD ran (including empty vec if no faces), or `None` if
/// SCRFD is not installed or failed to run.
pub fn detect_faces_scrfd_rgb(
    rgb: &RgbImage,
    min_confidence: f32,
    tiled: bool,
) -> Option<Vec<RawFaceDetection>> {
    let session = get_or_load_session(FaceModelKind::Scrfd10gDetector)?;
    let (iw, ih) = rgb.dimensions();
    if iw < 16 || ih < 16 {
        return Some(Vec::new());
    }

    // Whole-image pass first (best-centered detections win NMS ties)
    let mut merged = run_scrfd_on_rgb(&session, rgb, min_confidence).ok()?;

    if tiled && iw.max(ih) >= 1000 {
        for (tx0, ty0, tw, th) in tile_regions_3x2() {
            let px0 = (tx0 * iw as f32).floor() as u32;
            let py0 = (ty0 * ih as f32).floor() as u32;
            let pw = ((tw * iw as f32).ceil() as u32).clamp(32, iw - px0);
            let ph = ((th * ih as f32).ceil() as u32).clamp(32, ih - py0);
            let tile = image::imageops::crop_imm(rgb, px0, py0, pw, ph).to_image();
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

    // Collect borrowed output slices grouped by (anchor_count, feature_dim) — zero extra copies
    let mut stride_scores: [Option<&[f32]>; 3] = [None; 3];
    let mut stride_bboxes: [Option<&[f32]>; 3] = [None; 3];
    let mut stride_kps: [Option<&[f32]>; 3] = [None; 3];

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
        let last_dim = shape.last().copied().unwrap_or(1).max(1) as usize;
        let anchor_cnt = slice.len() / last_dim;

        if let Some(s_idx) = expected_anchors.iter().position(|&a| a == anchor_cnt) {
            match last_dim {
                1 => stride_scores[s_idx] = Some(slice),
                4 => stride_bboxes[s_idx] = Some(slice),
                10 => stride_kps[s_idx] = Some(slice),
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
        let (Some(scores), Some(bboxes)) = (stride_scores[s_idx], stride_bboxes[s_idx]) else {
            continue;
        };
        let kps_opt = stride_kps[s_idx];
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

                // The tight detector box is the stored `faceRect` (SwiftUI stores Vision's tight
                // `boundingBox`); display crops pad it themselves.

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
                    x: x1,
                    y: y1,
                    w: bw,
                    h: bh,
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
        // SwiftUI (`createArcFaceAlignedCrop`) aligns on the two eyes only, and only when they
        // are at least 20 px apart; matching it keeps both apps' embeddings in one space.
        let eye_dist = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
        let (src_pts, dst_pts): (Vec<(f32, f32)>, Vec<(f32, f32)>) = if eye_dist >= 20.0 {
            (
                vec![p0, p1],
                vec![ARCFACE_TEMPLATE_5PT[0], ARCFACE_TEMPLATE_5PT[1]],
            )
        } else {
            (Vec::new(), Vec::new())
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

    // Fallback (SwiftUI): the face box expanded by 15 %, resized to 112×112.
    let (bx, by, bw, bh) = (
        bbox.0 - bbox.2 * 0.075,
        bbox.1 - bbox.3 * 0.075,
        bbox.2 * 1.15,
        bbox.3 * 1.15,
    );
    let x0 = (bx * iw as f32).round().clamp(0.0, (iw - 1) as f32) as u32;
    let y0 = (by * ih as f32).round().clamp(0.0, (ih - 1) as f32) as u32;
    let cw = (bw * iw as f32).round().clamp(4.0, (iw - x0) as f32) as u32;
    let ch = (bh * ih as f32).round().clamp(4.0, (ih - y0) as f32) as u32;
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
/// Returns `None` if neither SwiftUI's Core ML model nor `glintr100.onnx` is available.
pub fn embed_face_auraface(aligned_112: &RgbImage) -> Option<Vec<f32>> {
    // SwiftUI's Core ML conversion of the same model, when this Mac has it (same embedding
    // space); the ONNX download otherwise, or if Core ML fails.
    if cfg!(target_os = "macos") {
        let input = prepare_auraface_input(aligned_112);
        if let Some(vec) = crate::coreml_auraface::embed(&input) {
            return Some(vec);
        }
    }
    embed_face_auraface_onnx(aligned_112)
}

/// [`embed_face_auraface`] through `glintr100.onnx` only.
pub(crate) fn embed_face_auraface_onnx(aligned_112: &RgbImage) -> Option<Vec<f32>> {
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

    // --- SwiftUI PR #170: launch auto-download, progress, failure classification ---

    const NONE_INSTALLED: NeuralFaceStatus = NeuralFaceStatus {
        scrfd_installed: false,
        auraface_installed: false,
        auraface_coreml: false,
    };
    const ALL_INSTALLED: NeuralFaceStatus = NeuralFaceStatus {
        scrfd_installed: true,
        auraface_installed: true,
        auraface_coreml: false,
    };

    #[test]
    fn swiftui_coreml_model_counts_and_scrfd_is_never_auto_downloaded() {
        let coreml_only = NeuralFaceStatus { auraface_coreml: true, ..NONE_INSTALLED };
        assert!(coreml_only.auraface_ready());
        assert!(coreml_only.auto_download_specs().is_empty());
        assert!(!FaceModelDownloadState::new(coreml_only, false).should_auto_download());
        // Launch fetches AuraFace only; SCRFD-10G waits for an explicit Download.
        let names = |specs: Vec<FaceModelSpec>| specs.iter().map(|s| s.filename).collect::<Vec<_>>();
        assert_eq!(names(NONE_INSTALLED.auto_download_specs()), vec![AURAFACE_SPEC.filename]);
        let aura_only = NeuralFaceStatus { auraface_installed: true, ..NONE_INSTALLED };
        assert!(!FaceModelDownloadState::new(aura_only, false).should_auto_download());
        if SCRFD_SUPPORTED {
            assert!(!aura_only.all_installed());
            assert_eq!(names(aura_only.missing_specs()), vec![SCRFD_10G_SPEC.filename]);
            assert_eq!(names(coreml_only.missing_specs()), vec![SCRFD_10G_SPEC.filename]);
        } else {
            // macOS: Apple Vision finds faces, so AuraFace alone is everything.
            assert!(aura_only.all_installed() && coreml_only.all_installed());
            assert!(aura_only.missing_specs().is_empty());
            assert_eq!(aura_only.detector_label(), "Apple Vision (Native)");
        }
    }

    #[test]
    fn auto_download_runs_when_models_missing_and_not_removed() {
        let state = FaceModelDownloadState::new(NONE_INSTALLED, false);
        assert!(state.should_auto_download());
        assert_eq!(state.availability(), FaceModelAvailability::NotInstalled);
        let files: Vec<_> = state
            .installed
            .missing_specs()
            .iter()
            .map(|s| s.filename)
            .collect();
        if SCRFD_SUPPORTED {
            assert_eq!(files, vec![SCRFD_10G_SPEC.filename, AURAFACE_SPEC.filename]);
        } else {
            assert_eq!(files, vec![AURAFACE_SPEC.filename]);
        }

        // Only AuraFace missing still triggers a (single-model) download.
        let partial = FaceModelDownloadState::new(
            NeuralFaceStatus {
                scrfd_installed: true,
                auraface_installed: false,
                auraface_coreml: false,
            },
            false,
        );
        assert!(partial.should_auto_download());
        assert_eq!(partial.installed.missing_specs().len(), 1);
        assert_eq!(partial.installed.missing_summary(), "AuraFace (~261 MB)");
        assert_eq!(
            NONE_INSTALLED.missing_summary(),
            if SCRFD_SUPPORTED { "AuraFace + SCRFD-10G (~278 MB)" } else { "AuraFace (~261 MB)" }
        );
    }

    #[test]
    fn auto_download_skips_when_user_removed_installed_or_busy() {
        assert!(!FaceModelDownloadState::new(NONE_INSTALLED, true).should_auto_download());
        assert!(!FaceModelDownloadState::new(ALL_INSTALLED, false).should_auto_download());

        let mut busy = FaceModelDownloadState::new(NONE_INSTALLED, false);
        busy.begin(false);
        assert!(!busy.should_auto_download());

        let mut removed = FaceModelDownloadState::new(ALL_INSTALLED, false);
        removed.record_user_removal(NONE_INSTALLED);
        assert!(removed.user_removed);
        assert!(!removed.should_auto_download());
        assert_eq!(removed.availability(), FaceModelAvailability::NotInstalled);
    }

    #[test]
    fn manual_download_clears_user_removed_flag_but_auto_does_not() {
        let mut state = FaceModelDownloadState::new(NONE_INSTALLED, true);
        state.begin(false);
        assert!(
            state.user_removed,
            "a background attempt must not clear the opt-out"
        );
        state.finish(NONE_INSTALLED, Ok(()));

        let generation = state.generation();
        assert!(state.begin(true) > generation);
        assert!(!state.user_removed, "manual download clears the opt-out");
        assert_eq!(
            state.availability(),
            FaceModelAvailability::Downloading(0.0)
        );
        state.finish(ALL_INSTALLED, Ok(()));
        assert_eq!(state.availability(), FaceModelAvailability::Ready);
        assert!(!state.should_auto_download());
    }

    #[test]
    fn cancelling_a_download_counts_as_declining_auto_download() {
        let mut state = FaceModelDownloadState::new(NONE_INSTALLED, false);
        state.begin(false);
        state.finish(NONE_INSTALLED, Err(FaceModelDownloadError::cancelled()));
        assert!(state.user_removed);
        assert!(state.last_error.is_none());
        assert_eq!(state.availability(), FaceModelAvailability::NotInstalled);
        assert!(!state.should_auto_download());
    }

    #[test]
    fn progress_fraction_reserves_last_five_percent_for_preparing() {
        let total = AURAFACE_SPEC.byte_count;
        assert_eq!(face_model_download_fraction(0, total), 0.0);
        let half = face_model_download_fraction(total / 2, total);
        assert!((half - 0.475).abs() < 1e-4, "half = {half}");
        assert!(!face_model_progress_is_preparing(
            face_model_download_fraction(total * 99 / 100, total)
        ));
        let done = face_model_download_fraction(total, total);
        assert!(face_model_progress_is_preparing(done));
        // Over-reporting (e.g. a racing reader) is clamped to the download share.
        assert_eq!(face_model_download_fraction(total * 2, total), done);
        assert!(face_model_progress_is_preparing(
            face_model_download_fraction(0, 0)
        ));

        assert_eq!(face_model_progress_percent(0.42), 42);
        assert_eq!(face_model_progress_percent(0.949), 94);
        assert_eq!(face_model_progress_percent(1.7), 100);
        assert_eq!(
            face_model_progress_label(0.42),
            "Downloading face model (42%)"
        );
        assert_eq!(
            face_model_progress_label(0.949),
            "Downloading face model (94%)"
        );
        assert_eq!(face_model_progress_label(0.95), "Preparing face model…");
        assert_eq!(face_model_progress_label(1.0), "Preparing face model…");
    }

    #[test]
    fn transfer_progress_spans_every_model_in_the_batch() {
        let specs = [SCRFD_10G_SPEC, AURAFACE_SPEC];
        let progress = FaceModelTransferProgress::new(&specs);
        let total = SCRFD_10G_SPEC.byte_count + AURAFACE_SPEC.byte_count;
        assert_eq!(progress.fraction(), 0.0);

        progress.report_current(SCRFD_10G_SPEC.byte_count);
        let scrfd_done = face_model_download_fraction(SCRFD_10G_SPEC.byte_count, total);
        assert_eq!(progress.fraction(), scrfd_done);
        progress.finish_model(&SCRFD_10G_SPEC);
        assert_eq!(progress.fraction(), scrfd_done);
        assert!(!face_model_progress_is_preparing(progress.fraction()));

        progress.report_current(AURAFACE_SPEC.byte_count / 2);
        assert!(progress.fraction() > scrfd_done);
        progress.report_current(AURAFACE_SPEC.byte_count);
        assert!(face_model_progress_is_preparing(progress.fraction()));
    }

    #[test]
    fn progress_updates_are_monotonic_and_throttled() {
        let mut state = FaceModelDownloadState::new(NONE_INSTALLED, false);
        assert!(!state.update_progress(0.5), "no progress while idle");
        state.begin(false);
        assert!(
            !state.update_progress(0.005),
            "sub-1% changes don't repaint"
        );
        assert!(state.update_progress(0.02));
        assert!(!state.update_progress(0.01), "never moves backwards");
        assert_eq!(state.progress(), Some(0.02));
        assert!(state.update_progress(0.945));
        assert!(
            state.update_progress(0.951),
            "crossing into Preparing always repaints"
        );
        assert_eq!(
            state.availability(),
            FaceModelAvailability::Downloading(0.951)
        );
    }

    #[test]
    fn curl_failures_classify_offline_versus_other() {
        for code in [5, 6, 7, 28, 55, 56] {
            assert_eq!(
                classify_curl_exit_code(Some(code)),
                FaceModelDownloadFailure::Offline,
                "curl exit {code}"
            );
        }
        // 22 = HTTP error via --fail, 23 = write error, 37 = unreadable file://, None = signal.
        for code in [Some(22), Some(23), Some(37), None] {
            assert_eq!(
                classify_curl_exit_code(code),
                FaceModelDownloadFailure::Other
            );
        }
    }

    #[test]
    fn failure_kinds_map_to_distinct_availability_and_copy() {
        let mut state = FaceModelDownloadState::new(NONE_INSTALLED, false);
        let cases = [
            (
                FaceModelDownloadFailure::Offline,
                FaceModelAvailability::Offline,
            ),
            (
                FaceModelDownloadFailure::VerificationFailed,
                FaceModelAvailability::VerificationFailed,
            ),
            (
                FaceModelDownloadFailure::Other,
                FaceModelAvailability::Failed,
            ),
        ];
        for (kind, expected) in cases {
            state.begin(true);
            state.finish(
                NONE_INSTALLED,
                Err(FaceModelDownloadError::new(kind, "boom")),
            );
            assert_eq!(state.availability(), expected);
            assert!(!state.user_removed);
        }
        state.begin(true);
        state.finish(
            NONE_INSTALLED,
            Err(FaceModelDownloadError::new(
                FaceModelDownloadFailure::Offline,
                "x",
            )),
        );
        assert_eq!(
            state.missing_title(),
            "Face recognition model not downloaded (offline)"
        );
        assert!(state.missing_subtitle().contains("Connect to the internet"));
        state.begin(true);
        state.finish(
            NONE_INSTALLED,
            Err(FaceModelDownloadError::new(
                FaceModelDownloadFailure::VerificationFailed,
                "SHA-256 mismatch",
            )),
        );
        assert_eq!(
            state.missing_title(),
            "Face recognition model download failed"
        );
        assert_eq!(state.missing_subtitle(), "SHA-256 mismatch");
        // A new attempt clears the previous failure.
        state.begin(true);
        assert!(state.last_error.is_none());
    }

    #[test]
    fn expanded_banner_copy_names_the_missing_models() {
        let both = FaceModelDownloadState::new(NONE_INSTALLED, false);
        if !SCRFD_SUPPORTED {
            assert_eq!(
                both.expanded_message(),
                "The AuraFace face recognition model isn't downloaded yet. Download it (~261 MB from Hugging Face) to scan and match faces on this computer."
            );
            return;
        }
        assert_eq!(
            both.expanded_message(),
            "The AuraFace + SCRFD-10G face recognition models aren't downloaded yet. Download them (~278 MB from Hugging Face) to scan and match faces on this computer."
        );
        let mut detector_only = FaceModelDownloadState::new(
            NeuralFaceStatus {
                scrfd_installed: false,
                auraface_installed: true,
                auraface_coreml: false,
            },
            false,
        );
        assert!(detector_only.expanded_message().starts_with(
            "The SCRFD-10G face detection model isn't downloaded yet. Download it (~17 MB"
        ));
        detector_only.begin(false);
        detector_only.update_progress(0.5);
        assert!(
            detector_only
                .expanded_message()
                .starts_with("Downloading the SCRFD-10G face detection model (50%)")
        );
        detector_only.update_progress(0.97);
        assert_eq!(
            detector_only.expanded_message(),
            "Preparing the SCRFD-10G face detection model on this computer…"
        );
    }

    fn curl_available() -> bool {
        Command::new("curl")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "apa-face-model-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file_spec(url: String, byte_count: u64) -> FaceModelSpec {
        FaceModelSpec {
            kind: FaceModelKind::Scrfd10gDetector,
            display_name: "test model",
            filename: "test_model.onnx",
            download_url: Box::leak(url.into_boxed_str()),
            sha256: SCRFD_10G_SPEC.sha256,
            approx_mb: 1,
            byte_count,
        }
    }

    #[test]
    fn download_reports_verification_and_other_failures_without_installing() {
        if !curl_available() {
            eprintln!("curl not available; skipping");
            return;
        }
        let src_dir = scratch_dir("src");
        let dest_dir = scratch_dir("dest");
        let payload = src_dir.join("payload.bin");
        std::fs::write(&payload, vec![7u8; 4096]).unwrap();
        let url = format!("file://{}", payload.display());
        let cancel = AtomicBool::new(false);
        let max_seen = AtomicU64::new(0);
        let track = |b: u64| {
            max_seen.fetch_max(b, Ordering::Relaxed);
        };

        // Wrong size → verification failed (checked before hashing).
        let err = download_and_verify_model_into(
            &dest_dir,
            &file_spec(url.clone(), 1234),
            &cancel,
            track,
        )
        .unwrap_err();
        assert_eq!(
            err.kind,
            FaceModelDownloadFailure::VerificationFailed,
            "{err}"
        );
        assert_eq!(
            max_seen.load(Ordering::Relaxed),
            4096,
            "progress saw the downloaded bytes"
        );

        // Right size, wrong digest → verification failed.
        let err = download_and_verify_model_into(&dest_dir, &file_spec(url, 4096), &cancel, |_| {})
            .unwrap_err();
        assert_eq!(
            err.kind,
            FaceModelDownloadFailure::VerificationFailed,
            "{err}"
        );

        // Missing source file → curl error that is not "offline".
        let missing = format!("file://{}", src_dir.join("missing.bin").display());
        let err =
            download_and_verify_model_into(&dest_dir, &file_spec(missing, 4096), &cancel, |_| {})
                .unwrap_err();
        assert_eq!(err.kind, FaceModelDownloadFailure::Other, "{err}");

        // Cancelled before starting.
        cancel.store(true, Ordering::Relaxed);
        let err = download_and_verify_model_into(
            &dest_dir,
            &file_spec("file:///dev/null".to_string(), 1),
            &cancel,
            |_| {},
        )
        .unwrap_err();
        assert_eq!(err.kind, FaceModelDownloadFailure::Cancelled);

        // Nothing (neither the model nor a temp file) was left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&dest_dir).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "left files behind: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dest_dir);
    }

    /// A process id that just exited (reaped, so nothing answers to it).
    #[cfg(unix)]
    fn dead_pid() -> u32 {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    fn age(path: &Path, secs: u64) {
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(when)
            .unwrap();
    }

    #[test]
    fn partial_download_names_carry_their_process_id() {
        assert_eq!(partial_download_pid(".glintr100.onnx.download_4242_17000000001.tmp"), Some(4242));
        assert_eq!(partial_download_pid(".a.b.onnx.download_7_1.tmp"), Some(7));
        for other in [
            "glintr100.onnx",
            ".glintr100.onnx.download_4242.tmp",
            ".glintr100.onnx.download_x_1.tmp",
            ".glintr100.onnx.download_1_x.tmp",
            ".DS_Store",
            "notes.tmp",
        ] {
            assert_eq!(partial_download_pid(other), None, "{other}");
        }
    }

    #[test]
    fn stale_partial_downloads_are_cleaned_but_active_ones_kept() {
        let dir = scratch_dir("stale");
        let ours = std::process::id();
        let partial = |file: &str, pid: u32| dir.join(format!(".{file}.download_{pid}_1.tmp"));
        let ours_idle = partial(SCRFD_10G_SPEC.filename, ours);
        let ours_fresh = partial(AURAFACE_SPEC.filename, ours);
        let installed = dir.join(SCRFD_10G_SPEC.filename);
        let unrelated = dir.join(".notes.tmp");
        for p in [&ours_idle, &ours_fresh, &installed, &unrelated] {
            std::fs::write(p, b"partial").unwrap();
        }
        for p in [&ours_idle, &installed, &unrelated] {
            age(p, 600);
        }
        #[cfg(unix)]
        let (killed, other_live) = {
            // A killed session's file goes at once; a live process's recent file stays.
            let killed = partial("birefnet_lite.onnx", dead_pid());
            let other_live = partial(AURAFACE_SPEC.filename, 1);
            std::fs::write(&killed, b"partial").unwrap();
            std::fs::write(&other_live, b"partial").unwrap();
            (killed, other_live)
        };

        remove_stale_partial_downloads(&dir);
        assert!(!ours_idle.exists(), "idle partial download is removed");
        assert!(ours_fresh.exists(), "recently written partial download is kept");
        assert!(installed.exists(), "installed model is untouched");
        assert!(unrelated.exists(), "other files are untouched");
        #[cfg(unix)]
        {
            assert!(!killed.exists(), "a dead session's partial download is removed");
            assert!(other_live.exists(), "a live process's recent download is kept");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The next download cleans up after a killed one, even when its model is already there.
    #[cfg(unix)]
    #[test]
    fn downloads_clean_up_partial_files_from_killed_sessions() {
        if !curl_available() {
            eprintln!("curl not available; skipping");
            return;
        }
        let dest_dir = scratch_dir("killed");
        let left = dest_dir.join(format!(".glintr100.onnx.download_{}_1.tmp", dead_pid()));
        std::fs::write(&left, b"partial").unwrap();
        let cancel = AtomicBool::new(false);
        let missing = format!("file://{}", dest_dir.join("missing.bin").display());
        let _ = download_and_verify_model_into(&dest_dir, &file_spec(missing, 1), &cancel, |_| {});
        assert!(!left.exists());
        let _ = std::fs::remove_dir_all(&dest_dir);
    }

    /// Network smoke test: `cargo test --bin aagedal-photo-agent -- --ignored pinned_scrfd`.
    #[test]
    #[ignore]
    fn pinned_scrfd_download_reports_live_progress_and_verifies() {
        let dest_dir = scratch_dir("net");
        let cancel = AtomicBool::new(false);
        let samples = Mutex::new(Vec::<u64>::new());
        let path = download_and_verify_model_into(&dest_dir, &SCRFD_10G_SPEC, &cancel, |b| {
            samples.lock().unwrap().push(b)
        })
        .expect("pinned SCRFD downloads and verifies");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), SCRFD_10G_SPEC.byte_count);
        let samples = samples.into_inner().unwrap();
        assert_eq!(samples.last().copied(), Some(SCRFD_10G_SPEC.byte_count));
        assert!(
            samples.iter().any(|&b| b > 0 && b < SCRFD_10G_SPEC.byte_count),
            "expected intermediate progress samples, got {} samples",
            samples.len()
        );
        let _ = std::fs::remove_dir_all(&dest_dir);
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
