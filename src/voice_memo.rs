//! Voice Memo WAV-to-photo association, SHA-256 integrity verification, playback helper,
//! and local FFmpeg Whisper transcription pipeline (matching SwiftUI
//! `CaptionVoiceMemoAssociationService`, `CaptionVoiceMemoPlaybackService`, and
//! `FFmpegWhisperJobRunner`).

use crate::ingest::sha256_file;
use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Persisted settings for local FFmpeg Whisper + Silero VAD voice memo transcription
/// (`transcription_settings.json`, matching SwiftUI `Settings -> Transcription`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranscriptionSettings {
    pub ffmpeg_path: String,
    pub whisper_model_path: String,
    pub silero_vad_model_path: String,
    pub enable_silero_vad: bool,
    pub vad_threshold: f32,
    pub language: String,
    /// Optional IPTC target field when auto-applying transcripts (`""`, `"description"`, `"headline"`, `"instructions"`).
    pub auto_apply_field: String,
}

impl Default for TranscriptionSettings {
    /// Prefers what the SwiftUI app already set up: the model named by
    /// `voiceMemo.whisper.downloadableModel` in its `WhisperModels` folder, and its bundled
    /// FFmpeg Whisper runtime and Silero VAD model.
    fn default() -> Self {
        let models = app_config_dir().join("models");
        let runtime = crate::dictation::managed_whisper_runtime();
        let swift_model = crate::dictation::whisper_models_dir().join(
            crate::dictation::whisper_model_file_name(
                &crate::dictation::DictationSettings::load().whisper_model_id,
            ),
        );
        let whisper_model = if swift_model.is_file() {
            swift_model
        } else {
            models.join("ggml-base.bin")
        };
        let vad_model = runtime
            .as_ref()
            .and_then(|r| r.vad_model.clone())
            .unwrap_or_else(|| models.join("ggml-silero-v5.1.2.bin"));
        Self {
            ffmpeg_path: runtime
                .map(|r| r.ffmpeg.to_string_lossy().into_owned())
                .unwrap_or_else(detect_ffmpeg_binary),
            whisper_model_path: whisper_model.to_string_lossy().into_owned(),
            silero_vad_model_path: vad_model.to_string_lossy().into_owned(),
            enable_silero_vad: true,
            vad_threshold: 0.5,
            language: "auto".to_string(),
            auto_apply_field: String::new(),
        }
    }
}

pub fn detect_ffmpeg_binary() -> String {
    for cand in [
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
        "/usr/bin/ffmpeg",
        "ffmpeg",
    ] {
        if cand == "ffmpeg" || Path::new(cand).is_file() {
            return cand.to_string();
        }
    }
    "ffmpeg".to_string()
}

pub fn transcription_settings_path() -> PathBuf {
    app_config_dir().join("transcription_settings.json")
}

pub fn load_transcription_settings() -> TranscriptionSettings {
    std::fs::read_to_string(transcription_settings_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_transcription_settings(settings: &TranscriptionSettings) -> Result<()> {
    let path = transcription_settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct FfmpegWhisperProbe {
    pub ffmpeg_found: bool,
    pub ffmpeg_version: Option<String>,
    pub has_whisper_filter: bool,
    pub whisper_model_exists: bool,
    pub silero_vad_exists: bool,
}

pub fn probe_ffmpeg_whisper(settings: &TranscriptionSettings) -> FfmpegWhisperProbe {
    let bin = if settings.ffmpeg_path.trim().is_empty() {
        "ffmpeg"
    } else {
        settings.ffmpeg_path.trim()
    };
    let mut probe = FfmpegWhisperProbe {
        whisper_model_exists: Path::new(settings.whisper_model_path.trim()).is_file(),
        silero_vad_exists: Path::new(settings.silero_vad_model_path.trim()).is_file(),
        ..Default::default()
    };
    if let Ok(out) = Command::new(bin).arg("-version").output()
        && out.status.success()
    {
        probe.ffmpeg_found = true;
        probe.ffmpeg_version = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .map(|s| s.trim().to_string());
    }
    if probe.ffmpeg_found
        && let Ok(out) = Command::new(bin).args(["-hide_banner", "-filters"]).output()
        && out.status.success()
    {
        let txt = String::from_utf8_lossy(&out.stdout);
        probe.has_whisper_filter = txt.lines().any(|l| l.contains(" whisper "));
    }
    probe
}

/// Discovered voice memo item in a folder for batch transcription UI.
#[derive(Debug, Clone)]
pub struct FolderVoiceMemoEntry {
    pub photo_path: PathBuf,
    pub wav_path: PathBuf,
    pub existing_transcript: Option<String>,
}

/// Scan a folder for all photos with a matching same-stem `.WAV`/`.wav` voice memo.
pub fn discover_folder_voice_memos(folder: &Path) -> Vec<FolderVoiceMemoEntry> {
    let Ok(rd) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    files.sort();
    let mut out = Vec::new();
    for p in files {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "wav" || ext == "xmp" || ext == "json" || ext == "txt" {
            continue;
        }
        if let Some(wav) = discover_same_stem_wav(&p) {
            let existing_transcript = load_verified_voice_memo(&p)
                .ok()
                .flatten()
                .and_then(|(rec, _)| rec.transcript);
            out.push(FolderVoiceMemoEntry {
                photo_path: p,
                wav_path: wav,
                existing_transcript,
            });
        }
    }
    out
}

/// Durable association & optional transcript record stored in
/// `{folder}/.photo_metadata/{photo_filename}.voice_memo.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceMemoCompanionRecord {
    pub schema_version: u32,
    pub photo_file_name: String,
    pub photo_sha256: String,
    pub audio_file_name: String,
    pub audio_sha256: String,
    pub associated_at_utc: String,
    pub transcript: Option<String>,
    pub language: Option<String>,
    pub transcribed_at_utc: Option<String>,
}

impl Default for VoiceMemoCompanionRecord {
    fn default() -> Self {
        Self {
            schema_version: 1,
            photo_file_name: String::new(),
            photo_sha256: String::new(),
            audio_file_name: String::new(),
            audio_sha256: String::new(),
            associated_at_utc: Utc::now().to_rfc3339(),
            transcript: None,
            language: None,
            transcribed_at_utc: None,
        }
    }
}

pub fn voice_memo_record_path(photo_path: &Path) -> Option<PathBuf> {
    let parent = photo_path.parent()?;
    let fname = photo_path.file_name()?.to_str()?;
    Some(
        parent
            .join(".photo_metadata")
            .join(format!("{fname}.voice_memo.json")),
    )
}

/// Discover a unique same-stem `.WAV` / `.wav` voice memo next to `photo_path` (Sony/Nikon/Canon convention).
pub fn discover_same_stem_wav(photo_path: &Path) -> Option<PathBuf> {
    let parent = photo_path.parent()?;
    let stem = photo_path.file_stem()?.to_str()?;
    let entries = std::fs::read_dir(parent).ok()?;
    let mut matches: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
                && p.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(stem))
        })
        .collect();
    matches.sort();
    if matches.len() == 1 {
        matches.into_iter().next()
    } else {
        None
    }
}

fn sha256_hex_file(path: &Path) -> Result<String> {
    let digest = sha256_file(path)?;
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    Ok(s)
}

/// Verify and persist a SHA-256 bound photo ↔ WAV voice memo association in `.photo_metadata/`.
pub fn associate_voice_memo(
    photo_path: &Path,
    wav_path: &Path,
) -> Result<VoiceMemoCompanionRecord> {
    if !photo_path.is_file() {
        return Err(anyhow!("Photo file not found: {}", photo_path.display()));
    }
    if !wav_path.is_file() {
        return Err(anyhow!("WAV file not found: {}", wav_path.display()));
    }
    let photo_sha256 = sha256_hex_file(photo_path)?;
    let audio_sha256 = sha256_hex_file(wav_path)?;
    let rec = VoiceMemoCompanionRecord {
        schema_version: 1,
        photo_file_name: photo_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("photo")
            .to_string(),
        photo_sha256,
        audio_file_name: wav_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("memo.wav")
            .to_string(),
        audio_sha256,
        associated_at_utc: Utc::now().to_rfc3339(),
        transcript: None,
        language: None,
        transcribed_at_utc: None,
    };
    save_voice_memo_record(photo_path, &rec)?;
    Ok(rec)
}

pub fn save_voice_memo_record(photo_path: &Path, rec: &VoiceMemoCompanionRecord) -> Result<()> {
    let record_path = voice_memo_record_path(photo_path)
        .ok_or_else(|| anyhow!("Invalid photo path for voice memo sidecar"))?;
    if let Some(parent) = record_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(rec)?;
    let tmp = record_path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &record_path)?;
    Ok(())
}

/// Load an existing voice memo companion record and verify the linked WAV file matches its SHA-256 digest.
pub fn load_verified_voice_memo(photo_path: &Path) -> Result<Option<(VoiceMemoCompanionRecord, PathBuf)>> {
    let Some(record_path) = voice_memo_record_path(photo_path) else {
        return Ok(None);
    };
    if !record_path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&record_path)?;
    let rec: VoiceMemoCompanionRecord = serde_json::from_str(&text)?;
    let parent = photo_path
        .parent()
        .ok_or_else(|| anyhow!("Photo has no parent folder"))?;
    // Prevent path traversal or absolute path override from untrusted sidecar JSON
    let audio_rel = Path::new(&rec.audio_file_name);
    let mut comps = audio_rel.components();
    let is_single_normal = matches!(comps.next(), Some(std::path::Component::Normal(_)))
        && comps.next().is_none();
    if !is_single_normal {
        return Err(anyhow!(
            "Unsafe linked voice memo filename rejected: {}",
            rec.audio_file_name
        ));
    }
    let wav_path = parent.join(audio_rel);
    if !wav_path.is_file() {
        return Err(anyhow!(
            "Linked voice memo WAV missing: {}",
            rec.audio_file_name
        ));
    }
    let actual_sha = sha256_hex_file(&wav_path)?;
    if actual_sha != rec.audio_sha256 {
        return Err(anyhow!(
            "Voice memo WAV integrity mismatch (file modified since association)"
        ));
    }
    Ok(Some((rec, wav_path)))
}

/// Escapes a path for use as an FFmpeg filter option value.
pub fn escape_ffmpeg_filter_path(p: &Path) -> String {
    p.to_string_lossy()
        .replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "\\'")
        .replace(',', "\\,")
        .replace(';', "\\;")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace('=', "\\=")
}

/// Build the FFmpeg Whisper local transcription CLI argument vector (using FFmpeg's `whisper` filter),
/// optionally attaching a Silero VAD model (`vad_model` + `vad_threshold`).
pub fn build_ffmpeg_whisper_vad_args(
    wav_path: &Path,
    model_path: &Path,
    silero_vad_model: Option<&Path>,
    vad_threshold: f32,
    language: &str,
    out_txt_path: &Path,
) -> Vec<String> {
    let raw_lang = language.trim();
    let lang = if !raw_lang.is_empty()
        && raw_lang.len() <= 16
        && raw_lang
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        raw_lang
    } else {
        "auto"
    };
    let esc = escape_ffmpeg_filter_path;
    let mut filter = format!(
        "whisper=model={}:language={}",
        esc(model_path),
        lang,
    );
    if let Some(vad) = silero_vad_model
        && !vad.as_os_str().is_empty()
    {
        filter.push_str(&format!(
            ":vad_model={}:vad_threshold={:.2}",
            esc(vad),
            vad_threshold.clamp(0.05, 0.95)
        ));
    }
    filter.push_str(&format!(":format=text:destination={}", esc(out_txt_path)));
    vec![
        "-hide_banner".to_string(),
        "-nostats".to_string(),
        "-i".to_string(),
        wav_path.to_string_lossy().to_string(),
        "-af".to_string(),
        filter,
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ]
}

/// Build the FFmpeg Whisper local transcription CLI argument vector (using FFmpeg's `whisper` filter).
#[allow(dead_code)]
pub fn build_ffmpeg_whisper_args(
    wav_path: &Path,
    model_path: &Path,
    language: &str,
    out_txt_path: &Path,
) -> Vec<String> {
    build_ffmpeg_whisper_vad_args(wav_path, model_path, None, 0.5, language, out_txt_path)
}

/// A fresh path for FFmpeg Whisper's text output, under the real temporary folder: macOS's is
/// under `/var`, a symlink to `/private/var`, which SwiftUI's Whisper runner refuses.
fn whisper_transcript_temp_path() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    crate::dictation::real_temp_dir().join(format!(
        "apa_whisper_{}_{nanos}.txt",
        std::process::id()
    ))
}

/// Execute local FFmpeg Whisper (+ optional Silero VAD) on `wav_path`, verify SHA-256 integrity,
/// persist the resulting transcript into `.photo_metadata/{photo}.voice_memo.json`, and also write
/// `.photo_metadata/{stem}.transcript.txt` for `{voiceMemoTranscript}` variable expansion.
pub fn transcribe_voice_memo_with_ffmpeg(
    settings: &TranscriptionSettings,
    photo_path: &Path,
    wav_path: &Path,
) -> Result<VoiceMemoCompanionRecord> {
    let model_path = PathBuf::from(settings.whisper_model_path.trim());
    if !model_path.is_file() {
        return Err(anyhow!(
            "Whisper GGML model not found at {}. Configure in Settings → Transcription & AI.",
            model_path.display()
        ));
    }
    let vad_opt = if settings.enable_silero_vad {
        let vp = PathBuf::from(settings.silero_vad_model_path.trim());
        vp.is_file().then_some(vp)
    } else {
        None
    };

    // One FFmpeg Whisper job at a time, shared with description dictation.
    let Some(_lease) = crate::dictation::begin_transcription() else {
        return Err(anyhow!(crate::dictation::BUSY_MESSAGE));
    };
    let stem = photo_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("memo");
    let out_txt = whisper_transcript_temp_path();
    let args = build_ffmpeg_whisper_vad_args(
        wav_path,
        &model_path,
        vad_opt.as_deref(),
        settings.vad_threshold,
        &settings.language,
        &out_txt,
    );
    let bin = if settings.ffmpeg_path.trim().is_empty() {
        "ffmpeg"
    } else {
        settings.ffmpeg_path.trim()
    };
    let output = Command::new(bin)
        .args(&args)
        .output()
        .map_err(|e| anyhow!("Failed to invoke FFmpeg ('{bin}'): {e}"))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&out_txt);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!(
            "FFmpeg Whisper failed (ensure FFmpeg 8+ built with --enable-whisper): {}",
            stderr.lines().rev().take(4).collect::<Vec<_>>().join(" | ")
        ));
    }

    let transcript = std::fs::read_to_string(&out_txt)
        .with_context(|| "FFmpeg succeeded but produced no Whisper transcript output file")?
        .trim()
        .to_string();
    let _ = std::fs::remove_file(&out_txt);

    // Only associate & persist after FFmpeg succeeds so failed runs never wipe prior transcripts
    let mut rec = associate_voice_memo(photo_path, wav_path)?;
    rec.transcript = Some(transcript.clone());
    rec.language = Some(settings.language.trim().to_string());
    rec.transcribed_at_utc = Some(Utc::now().to_rfc3339());
    save_voice_memo_record(photo_path, &rec)?;

    // Also mirror plain transcript into `.photo_metadata/<stem>.transcript.txt` for `{voiceMemoTranscript}`
    if let Some(parent) = photo_path.parent() {
        let meta_dir = parent.join(".photo_metadata");
        let _ = std::fs::create_dir_all(&meta_dir);
        let _ = std::fs::write(meta_dir.join(format!("{stem}.transcript.txt")), &transcript);
    }

    Ok(rec)
}

/// Spawn non-blocking system audio playback for a voice memo WAV file.
#[allow(dead_code)]
pub fn spawn_voice_memo_playback(wav_path: &Path) -> Result<std::process::Child> {
    if !wav_path.is_file() {
        return Err(anyhow!("Audio file does not exist: {}", wav_path.display()));
    }
    #[cfg(target_os = "macos")]
    {
        Ok(std::process::Command::new("afplay").arg(wav_path).spawn()?)
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("paplay")
            .arg(wav_path)
            .spawn()
            .or_else(|_| std::process::Command::new("aplay").arg(wav_path).spawn())
            .map_err(|e| anyhow!("Failed to launch audio player (paplay/aplay): {e}"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Err(anyhow!("Voice memo audio playback is not supported on this OS"))
    }
}

/// Discovered local Whisper GGML model already downloaded by this app or a sibling app
/// (Aagedal Media Converter, Aagedal Agent Superviser, Handy, Hugging Face, Unsloth Studio,
/// or whisper.cpp). Read-only discovery: never copies, modifies, or deletes another app's files (PR #165).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredWhisperModel {
    pub path: PathBuf,
    pub file_name: String,
    pub source: String,
    pub byte_count: u64,
}

impl DiscoveredWhisperModel {
    pub fn display_title(&self) -> String {
        let mb = self.byte_count as f64 / (1024.0 * 1024.0);
        format!("{} ({:.0} MB) · {}", self.file_name, mb, self.source)
    }
}

/// Standard shared Whisper GGML model cache locations (matching SwiftUI `WhisperModelDiscovery`).
pub fn shared_whisper_model_locations(home: &Path) -> Vec<(PathBuf, &'static str)> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cache"));
    let hf = std::env::var_os("HF_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| cache.join("huggingface"));
    let hf_hub = std::env::var_os("HF_HUB_CACHE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| hf.join("hub"));
    let app_support = home.join("Library/Application Support");
    vec![
        (crate::dictation::whisper_models_dir(), "Photo Agent (Mac)"),
        (app_config_dir().join("models"), "Aagedal Photo Agent"),
        (
            app_support.join("AagedalMediaConverter/whisper-models"),
            "Aagedal Media Converter",
        ),
        (
            app_support.join("me.aagedal.AgentSuperviser/speech/models"),
            "Aagedal Agent Superviser",
        ),
        (app_support.join("com.pais.handy/models"), "Handy"),
        (hf_hub, "Hugging Face"),
        (home.join(".cache/huggingface/hub"), "Hugging Face"),
        (home.join(".unsloth/studio/models"), "Unsloth Studio"),
        (cache.join("unsloth"), "Unsloth Studio"),
        (home.join("Library/Caches/whisper.cpp"), "whisper.cpp"),
        (cache.join("whisper.cpp"), "whisper.cpp"),
    ]
}

/// Scan shared local app caches read-only for Whisper GGML `.bin` model files.
pub fn discover_shared_whisper_models() -> Vec<DiscoveredWhisperModel> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    discover_shared_whisper_models_in(&shared_whisper_model_locations(&home), 10 * 1024 * 1024)
}

pub fn discover_shared_whisper_models_in(
    locations: &[(PathBuf, &str)],
    min_bytes: u64,
) -> Vec<DiscoveredWhisperModel> {
    let mut found = Vec::new();
    let mut seen_physical = std::collections::HashSet::new();
    let mut seen_roots = std::collections::HashSet::new();

    for (root, source) in locations {
        if !root.is_dir() {
            continue;
        }
        let norm_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if !seen_roots.insert(norm_root) {
            continue;
        }
        let mut stack = vec![(root.clone(), 0usize)];
        let mut visited = 0usize;
        while let Some((dir, depth)) = stack.pop() {
            if depth > 6 || visited > 5_000 {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                visited += 1;
                if visited > 5_000 {
                    break;
                }
                let p = entry.path();
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                if name.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    if !matches!(name, "blobs" | "refs" | ".git" | "word-aligners") {
                        stack.push((p, depth + 1));
                    }
                    continue;
                }
                let is_bin = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("bin"));
                if !is_bin {
                    continue;
                }
                // Skip Silero VAD models so only Whisper models are listed
                if name.to_ascii_lowercase().contains("silero") {
                    continue;
                }
                let Ok(physical) = std::fs::canonicalize(&p) else {
                    continue;
                };
                let Ok(meta) = std::fs::metadata(&physical) else {
                    continue;
                };
                if !meta.is_file() || meta.len() < min_bytes {
                    continue;
                }
                if seen_physical.insert(physical.clone()) {
                    found.push(DiscoveredWhisperModel {
                        path: physical,
                        file_name: name.to_string(),
                        source: (*source).to_string(),
                        byte_count: meta.len(),
                    });
                }
            }
        }
    }
    found.sort_by(|a, b| {
        a.file_name
            .to_ascii_lowercase()
            .cmp(&b.file_name.to_ascii_lowercase())
            .then_with(|| a.source.cmp(&b.source))
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swift_whisper_models_come_first_and_are_the_default() {
        let home = PathBuf::from("/Users/example");
        let locations = shared_whisper_model_locations(&home);
        assert_eq!(locations[0], (crate::dictation::whisper_models_dir(), "Photo Agent (Mac)"));

        // Only with the data directory redirected: this writes into the SwiftUI model folder.
        if std::env::var_os("AAGEDAL_PHOTO_AGENT_DATA_DIR").is_none() {
            return;
        }
        let dir = crate::dictation::whisper_models_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let id = crate::dictation::DictationSettings::load().whisper_model_id;
        let model = dir.join(crate::dictation::whisper_model_file_name(&id));
        std::fs::write(&model, b"ggml").unwrap();
        assert_eq!(
            TranscriptionSettings::default().whisper_model_path,
            model.to_string_lossy()
        );
        let _ = std::fs::remove_file(&model);
    }

    #[test]
    fn whisper_output_goes_to_the_real_temporary_path() {
        let path = whisper_transcript_temp_path();
        let dir = path.parent().unwrap();
        assert_eq!(std::fs::canonicalize(dir).unwrap(), dir);
        #[cfg(target_os = "macos")]
        assert!(!path.starts_with("/var/"), "{}", path.display());
    }

    #[test]
    fn voice_memo_discovery_association_and_tamper_detection_work() {
        let tmp = std::env::temp_dir().join("apa_voice_memo_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let photo = tmp.join("DSC01234.ARW");
        let wav = tmp.join("DSC01234.WAV");
        std::fs::write(&photo, b"raw-photo-bytes").unwrap();
        std::fs::write(&wav, b"RIFF....WAVEfmt ").unwrap();

        let found = discover_same_stem_wav(&photo).unwrap();
        assert_eq!(found, wav);

        let mut rec = associate_voice_memo(&photo, &wav).unwrap();
        rec.transcript = Some("Goal scored in 72nd minute by Haaland.".into());
        rec.language = Some("en".into());
        rec.transcribed_at_utc = Some("2026-12-26T10:12:00Z".into());
        save_voice_memo_record(&photo, &rec).unwrap();

        let (loaded, loaded_wav) = load_verified_voice_memo(&photo).unwrap().unwrap();
        assert_eq!(loaded_wav, wav);
        assert_eq!(
            loaded.transcript.as_deref(),
            Some("Goal scored in 72nd minute by Haaland.")
        );

        // Tampering with WAV must trigger SHA-256 verification error
        std::fs::write(&wav, b"RIFF....TAMPERED").unwrap();
        assert!(load_verified_voice_memo(&photo).is_err());

        // FFmpeg Whisper + Silero VAD args format cleanly
        let args = build_ffmpeg_whisper_vad_args(
            &wav,
            Path::new("/models/ggml-base.bin"),
            Some(Path::new("/models/ggml-silero-v5.1.2.bin")),
            0.55,
            "no",
            Path::new("/tmp/out.txt"),
        );
        assert!(args.iter().any(|a| a.contains("whisper=model=")));
        assert!(args.iter().any(|a| a.contains("vad_model=")));
        assert!(args.iter().any(|a| a.contains("vad_threshold=0.55")));
        assert!(args.iter().any(|a| a.contains("language=no")));

        // Folder voice memo discovery finds the paired photo <-> WAV
        let discovered = discover_folder_voice_memos(&tmp);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].wav_path, wav);

        // Shared Whisper model discovery finds .bin models and skips Silero VAD & hidden files (PR #165)
        let models_dir = tmp.join("shared_models");
        std::fs::create_dir_all(&models_dir).unwrap();
        std::fs::write(models_dir.join("ggml-large-v3-turbo.bin"), vec![1u8; 64]).unwrap();
        std::fs::write(models_dir.join("ggml-silero-v5.1.2.bin"), vec![1u8; 64]).unwrap();
        std::fs::write(models_dir.join(".hidden.bin"), vec![1u8; 64]).unwrap();
        let found_models =
            discover_shared_whisper_models_in(&[(models_dir.clone(), "Aagedal Media Converter")], 16);
        assert_eq!(found_models.len(), 1);
        assert_eq!(found_models[0].file_name, "ggml-large-v3-turbo.bin");
        assert_eq!(found_models[0].source, "Aagedal Media Converter");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
