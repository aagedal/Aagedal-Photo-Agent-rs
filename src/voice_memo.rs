//! Voice Memo WAV-to-photo association, SHA-256 integrity verification, playback helper,
//! and local FFmpeg Whisper transcription pipeline (matching SwiftUI
//! `CaptionVoiceMemoAssociationService`, `CaptionVoiceMemoPlaybackService`, and
//! `FFmpegWhisperJobRunner`).

use crate::ingest::sha256_file;
use anyhow::{Result, anyhow};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
    let wav_path = parent.join(&rec.audio_file_name);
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

/// Build the FFmpeg Whisper local transcription CLI argument vector (using FFmpeg's `whisper` filter).
pub fn build_ffmpeg_whisper_args(
    wav_path: &Path,
    model_path: &Path,
    language: &str,
    out_txt_path: &Path,
) -> Vec<String> {
    let lang = if language.trim().is_empty() {
        "auto"
    } else {
        language.trim()
    };
    let esc = |p: &Path| {
        p.to_string_lossy()
            .replace('\\', "\\\\")
            .replace(':', "\\:")
            .replace('\'', "\\'")
    };
    let filter = format!(
        "whisper=model={}:language={}:format=text:destination={}",
        esc(model_path),
        lang,
        esc(out_txt_path)
    );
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

#[cfg(test)]
mod tests {
    use super::*;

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

        // FFmpeg Whisper args format cleanly
        let args = build_ffmpeg_whisper_args(
            &wav,
            Path::new("/models/ggml-base.bin"),
            "no",
            Path::new("/tmp/out.txt"),
        );
        assert!(args.iter().any(|a| a.contains("whisper=model=")));
        assert!(args.iter().any(|a| a.contains("language=no")));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
