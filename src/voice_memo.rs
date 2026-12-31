//! Voice memos next to photos: same-stem WAV discovery, playback, the custom FFmpeg Whisper
//! settings and shared Whisper model discovery. Transcripts live in SwiftUI's sidecar (see
//! [`crate::voice_memo_transcript`]); this module no longer writes its own records.

use crate::templates::app_config_dir;
use anyhow::{Result, anyhow};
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
    // One listing for the whole folder rather than one per photo.
    let wavs = WavIndex::scan(folder);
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
        if let Some(wav) = p.file_stem().and_then(|s| s.to_str()).and_then(|stem| wavs.unique(stem)) {
            // An older Rust record moves into the SwiftUI sidecar once.
            let _ = crate::voice_memo_transcript::migrate_legacy_transcript(&p);
            let existing_transcript = crate::voice_memo_transcript::reviewed_text_for(&p, None);
            out.push(FolderVoiceMemoEntry {
                photo_path: p,
                wav_path: wav,
                existing_transcript,
            });
        }
    }
    out
}

/// The voice-memo record older Rust builds wrote, `.photo_metadata/<filename>.voice_memo.json`.
/// Nothing writes it any more; it is read once to migrate its transcript into SwiftUI's sidecar
/// and travels with its photo so that migration can still happen after a copy or move.
pub fn voice_memo_record_path(photo_path: &Path) -> Option<PathBuf> {
    let name = photo_path.file_name()?.to_str()?;
    Some(
        photo_path
            .parent()?
            .join(crate::metadata_sidecar::DIRECTORY_NAME)
            .join(format!("{name}.voice_memo.json")),
    )
}

/// Discover a unique same-stem `.WAV` / `.wav` voice memo next to `photo_path` (Sony/Nikon/Canon convention).
pub fn discover_same_stem_wav(photo_path: &Path) -> Option<PathBuf> {
    let stem = photo_path.file_stem()?.to_str()?;
    WavIndex::scan(photo_path.parent()?).unique(stem)
}

/// [`discover_same_stem_wav`] for render paths: the folder's WAV files are listed once and
/// listed again when the folder's modification time changes (adding, removing or renaming a
/// file updates it) or the listing is a few seconds old (for volumes with coarse folder
/// times), so asking usually costs one `stat` instead of reading the folder and checking
/// every entry.
pub fn cached_same_stem_wav(photo_path: &Path) -> Option<PathBuf> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant, SystemTime};
    struct Cached {
        dir: PathBuf,
        modified: SystemTime,
        listed: Instant,
        index: WavIndex,
    }
    static CACHE: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();
    let parent = photo_path.parent()?;
    let stem = photo_path.file_stem()?.to_str()?;
    let Some(modified) = std::fs::metadata(parent).and_then(|m| m.modified()).ok() else {
        return WavIndex::scan(parent).unique(stem);
    };
    let mut cache = CACHE.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = cache.as_ref()
        && c.dir == parent
        && c.modified == modified
        && c.listed.elapsed() < Duration::from_secs(5)
    {
        return c.index.unique(stem);
    }
    let index = WavIndex::scan(parent);
    let found = index.unique(stem);
    *cache = Some(Cached { dir: parent.to_path_buf(), modified, listed: Instant::now(), index });
    found
}

/// The WAV files in one folder, by ASCII-lowercased file stem.
struct WavIndex(std::collections::HashMap<String, Vec<PathBuf>>);

impl WavIndex {
    fn scan(dir: &Path) -> Self {
        let mut by_stem: std::collections::HashMap<String, Vec<PathBuf>> = Default::default();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let is_wav = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
            if !is_wav || !path.is_file() {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                by_stem.entry(stem.to_ascii_lowercase()).or_default().push(path);
            }
        }
        Self(by_stem)
    }

    /// The one WAV with this stem (ignoring ASCII case), if there is exactly one.
    fn unique(&self, stem: &str) -> Option<PathBuf> {
        match self.0.get(&stem.to_ascii_lowercase())?.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        }
    }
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
    fn cached_wav_discovery_follows_folder_changes() {
        let tmp = std::env::temp_dir().join(format!("apa_wav_cache_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let photo = tmp.join("DSC00042.ARW");
        std::fs::write(&photo, b"raw").unwrap();
        std::fs::write(tmp.join("DSC00043.WAV"), b"RIFF").unwrap();
        assert_eq!(cached_same_stem_wav(&photo), None);

        let wav = tmp.join("dsc00042.wav");
        std::fs::write(&wav, b"RIFF").unwrap();
        assert_eq!(cached_same_stem_wav(&photo), Some(wav.clone()));
        assert_eq!(discover_same_stem_wav(&photo), Some(wav.clone()));

        std::fs::remove_file(&wav).unwrap();
        assert_eq!(cached_same_stem_wav(&photo), None);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn voice_memo_discovery_and_shared_models_work() {
        let tmp = std::env::temp_dir().join("apa_voice_memo_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let photo = tmp.join("DSC01234.ARW");
        let wav = tmp.join("DSC01234.WAV");
        std::fs::write(&photo, b"raw-photo-bytes").unwrap();
        std::fs::write(&wav, b"RIFF....WAVEfmt ").unwrap();

        let found = discover_same_stem_wav(&photo).unwrap();
        assert_eq!(found, wav);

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
