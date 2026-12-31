//! Voice-memo transcripts in SwiftUI's sidecar: `voiceMemoTranscript` in
//! `<folder>/.photo_metadata/<filename>.meta.json` (SwiftUI `VoiceMemoTranscriptRecord`,
//! `Models/MetadataSidecar.swift`, with `FFmpegWhisperTranscriptProvenance`).
//!
//! Records written here are complete and pass SwiftUI's decoder: [`validate_record_json`] is a
//! port of its `init(from:)` checks and every save runs it first, so an unreadable record is
//! never written. FFmpeg Whisper runs with SwiftUI's JSON output (`FFmpegWhisperJobRunner`) so
//! the record carries the segment evidence SwiftUI requires; Apple Speech records carry
//! SwiftUI's provider strings.
//!
//! The memo link itself (`.<photo>.voice-memo.json`, `VoiceMemoCompanionRepository`) is
//! SwiftUI's; this module only reads it for the association profile. Older Rust builds kept
//! transcripts in `.photo_metadata/<photo>.voice_memo.json`; [`migrate_legacy_transcript`]
//! copies one into the sidecar once and leaves the old file alone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::metadata_sidecar::{self, VoiceMemoTranscriptRecord};

/// The only association profile SwiftUI defines (`VoiceMemoAssociationProfile`).
pub const DEFAULT_ASSOCIATION_PROFILE: &str = "sony-dual-card-exact-capture-v1";
pub const WHISPER_PROVIDER: &str = "FFmpeg Whisper";
pub const APPLE_PROVIDER: &str = "Apple on-device speech";
pub const APPLE_PROVIDER_MODEL: &str = "System managed; exact version unavailable";
/// Provider strings for a transcript carried over from an older Rust record.
pub const MIGRATED_PROVIDER: &str = "Aagedal Photo Agent (earlier version)";
pub const MIGRATED_PROVIDER_MODEL: &str = "Unknown; migrated from an earlier transcript record";
pub const NO_SPEECH: &str = "Whisper recognized no speech. Check the voice memo with playback before trying again.";
pub const APPLE_NO_SPEECH: &str = "No speech was recognized in the voice memo.";
pub const REVIEWED_KEPT: &str =
    "This voice memo already has a reviewed transcript. It was not replaced.";
pub const MEMO_CHANGED: &str = "The voice memo changed while it was being transcribed. Try again.";

/// SwiftUI `WhisperDownloadableModel.catalog` pins (id, SHA-256).
const WHISPER_MODEL_PINS: [(&str, &str); 9] = [
    ("tiny", "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21"),
    ("base", "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"),
    ("small", "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b"),
    ("large-v3-turbo", "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69"),
    ("large-v3", "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2"),
    ("nb-tiny", "2f9dd799ee36b6a9c8d642e9b1df8ecf2135efdd5a91b1d9ca0b3c0decda535f"),
    ("nb-small", "a0fc1555f5bd51044b0ea88bb9b7891e1ee331a8087eddb0afc3a05839db48ab"),
    ("nb-medium", "f73141401d203ee77fc7ddf7bf97926a8a85fe85faa6066a6920e4815f48a73d"),
    ("nb-large", "0f2f66f22e11a7c7da3c582d8e5c89cb2c0011753ba9c7c9731e320a4ba33e76"),
];

// MARK: - Provenance

/// One Whisper segment, in integer milliseconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperSegment {
    pub start: i64,
    pub end: i64,
    pub text: String,
}

/// SwiftUI `FFmpegWhisperTranscriptProvenance`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperProvenance {
    #[serde(rename = "schemaVersion")]
    pub schema_version: i64,
    #[serde(rename = "buildIdentifier")]
    pub build_identifier: String,
    #[serde(rename = "executableSHA256")]
    pub executable_sha256: String,
    #[serde(rename = "executableByteCount")]
    pub executable_byte_count: i64,
    #[serde(rename = "modelIdentifier")]
    pub model_identifier: String,
    #[serde(rename = "modelSHA256")]
    pub model_sha256: String,
    #[serde(rename = "modelByteCount")]
    pub model_byte_count: i64,
    #[serde(rename = "requestedLanguage")]
    pub requested_language: String,
    #[serde(rename = "useGPU")]
    pub use_gpu: bool,
    pub translate: bool,
    pub segments: Vec<WhisperSegment>,
}

const PROVENANCE_KEYS: [&str; 11] = [
    "schemaVersion",
    "buildIdentifier",
    "executableSHA256",
    "executableByteCount",
    "modelIdentifier",
    "modelSHA256",
    "modelByteCount",
    "requestedLanguage",
    "useGPU",
    "translate",
    "segments",
];

fn is_lower_hex_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// SwiftUI `WhisperTranscriptionLanguage.isValid`.
pub fn is_valid_language(code: &str) -> bool {
    code == "auto"
        || code == "haw"
        || code == "yue"
        || (code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase()))
}

/// The segments' text as SwiftUI builds the editable draft: trimmed, without empty segments or
/// complete `[BLANK_AUDIO]` markers, joined with spaces.
pub fn editable_text(segments: &[WhisperSegment]) -> String {
    segments
        .iter()
        .map(|s| s.text.trim())
        .filter(|t| !t.is_empty() && t.to_lowercase() != "[blank_audio]")
        .collect::<Vec<_>>()
        .join(" ")
}

impl WhisperProvenance {
    pub fn editable_text(&self) -> String {
        editable_text(&self.segments)
    }

    /// SwiftUI `FFmpegWhisperTranscriptProvenance.validate()`.
    pub fn validate(&self) -> Result<(), String> {
        let schema_ok = (self.schema_version == 1 && !self.translate) || (self.schema_version == 2 && self.translate);
        let ok = schema_ok
            && !self.build_identifier.trim().is_empty()
            && !self.model_identifier.trim().is_empty()
            && self.build_identifier.len() <= 1024
            && self.model_identifier.len() <= 1024
            && self.executable_byte_count > 0
            && self.executable_byte_count <= 512 * 1024 * 1024
            && self.model_byte_count > 0
            && self.model_byte_count <= 4 * 1024 * 1024 * 1024
            && is_lower_hex_digest(&self.executable_sha256)
            && is_lower_hex_digest(&self.model_sha256)
            && is_valid_language(&self.requested_language)
            && !self.segments.is_empty()
            && self.segments.len() <= 20_000;
        if !ok {
            return Err("invalid Whisper provenance".into());
        }
        let mut previous = 0i64;
        let mut total = 0usize;
        for segment in &self.segments {
            if segment.start < previous || segment.end < segment.start || segment.text.len() > 64 * 1024 {
                return Err("invalid Whisper segment timing or size".into());
            }
            previous = segment.start;
            total += segment.text.len();
            if total > 8 * 1024 * 1024 {
                return Err("Whisper segments are too long".into());
            }
        }
        Ok(())
    }
}

/// Decodes provenance with SwiftUI's strictness: no unknown keys, every key present, segment
/// objects with exactly `start`, `end` and `text`, then `validate()`.
pub fn decode_provenance(value: &Value) -> Result<WhisperProvenance, String> {
    let object = value.as_object().ok_or("whisperProvenance is not an object")?;
    if let Some(unknown) = object.keys().find(|k| !PROVENANCE_KEYS.contains(&k.as_str())) {
        return Err(format!("unknown whisperProvenance key {unknown}"));
    }
    for key in ["schemaVersion", "executableByteCount", "modelByteCount"] {
        if !object.get(key).is_some_and(|v| v.is_i64() || v.is_u64()) {
            return Err(format!("{key} must be an integer"));
        }
    }
    let segments = object.get("segments").and_then(Value::as_array).ok_or("segments missing")?;
    for segment in segments {
        let fields = segment.as_object().ok_or("segment is not an object")?;
        let mut keys: Vec<&str> = fields.keys().map(String::as_str).collect();
        keys.sort_unstable();
        if keys != ["end", "start", "text"] {
            return Err("segment keys must be start, end and text".into());
        }
        if !fields["start"].is_i64() || !fields["end"].is_i64() {
            return Err("segment times must be integers".into());
        }
    }
    let provenance: WhisperProvenance = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    provenance.validate()?;
    Ok(provenance)
}

// MARK: - The SwiftUI decoder, as an oracle

const RECORD_KEYS: [&str; 13] = [
    "schemaVersion",
    "sourceImageFilename",
    "sourceMemoFilename",
    "memoByteCount",
    "memoSHA256",
    "associationProfileIdentifier",
    "localeIdentifier",
    "provider",
    "providerModel",
    "generatedAt",
    "generatedText",
    "reviewedText",
    "whisperProvenance",
];

/// Whether SwiftUI's `JSONDecoder` (`.iso8601` dates) reads `text` as a `Date`: an internet
/// date-time with whole seconds.
fn is_swift_iso8601(text: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(text).is_ok() && !text.contains('.') && text.len() >= 20
}

/// Port of SwiftUI `VoiceMemoTranscriptRecord.init(from:)`: `Ok` when SwiftUI would decode
/// this `voiceMemoTranscript` value, otherwise why not.
pub fn validate_record_json(value: &Value) -> Result<(), String> {
    let object = value.as_object().ok_or("voiceMemoTranscript is not an object")?;
    let version = object.get("schemaVersion").and_then(Value::as_i64).ok_or("schemaVersion missing")?;
    if version <= 0 {
        return Err("schemaVersion must be positive".into());
    }
    if version != 1 {
        return Err(format!("schemaVersion {version} is newer than 1 (read-only)"));
    }
    let string = |key: &str| object.get(key).and_then(Value::as_str).ok_or(format!("{key} missing"));
    for key in RECORD_KEYS.iter().filter(|k| !matches!(**k, "schemaVersion" | "memoByteCount" | "whisperProvenance")) {
        string(key)?;
    }
    let byte_count = object.get("memoByteCount").and_then(Value::as_i64).ok_or("memoByteCount missing")?;
    if !object["memoByteCount"].is_i64() && !object["memoByteCount"].is_u64() {
        return Err("memoByteCount must be an integer".into());
    }
    if !is_swift_iso8601(string("generatedAt")?) {
        return Err("generatedAt is not an ISO-8601 date with whole seconds".into());
    }
    let provider = string("provider")?;
    let provider_model = string("providerModel")?;
    let locale = string("localeIdentifier")?;
    let generated = string("generatedText")?;
    match object.get("whisperProvenance").filter(|v| !v.is_null()) {
        Some(raw) => {
            let provenance = decode_provenance(raw)?;
            if provider != WHISPER_PROVIDER
                || provider_model != provenance.model_identifier
                || locale != provenance.requested_language
                || generated != provenance.editable_text()
            {
                return Err("whisperProvenance does not match the record".into());
            }
        }
        None if provider == WHISPER_PROVIDER => return Err("FFmpeg Whisper records need whisperProvenance".into()),
        None => {}
    }
    let sha = string("memoSHA256")?;
    let complete = byte_count >= 0
        && is_lower_hex_digest(sha)
        && !string("associationProfileIdentifier")?.trim().is_empty()
        && !locale.trim().is_empty()
        && !provider.trim().is_empty()
        && !provider_model.trim().is_empty()
        && !generated.trim().is_empty();
    if !complete {
        return Err(tr!("Voice-memo transcript provenance is incomplete or invalid.").into());
    }
    Ok(())
}

// MARK: - FFmpeg Whisper JSON output

/// SwiftUI `FFmpegWhisperJSONParser.parse`: newline-delimited `{"start","end","text"}` objects
/// (optionally with FFmpeg 9.1's `p` and `language`), integer milliseconds, starts never going
/// backwards. Fails with [`NO_SPEECH`] when nothing but silence markers came back.
pub fn parse_whisper_json(data: &[u8]) -> Result<Vec<WhisperSegment>> {
    const UNREADABLE: &str = "Transcription returned a result the app couldn't read. Try again; if it keeps failing, remove and download the model again in Settings → Transcription. If you chose custom files, check that they're compatible.";
    const TOO_LONG: &str = "The transcript was too long to use. Try a shorter voice memo.";
    if data.len() > 8 * 1024 * 1024 {
        return Err(anyhow!(crate::l10n::tr(TOO_LONG)));
    }
    let mut segments = Vec::new();
    let mut previous_start = 0i64;
    let mut text_bytes = 0usize;
    let mut has_text = false;
    for line in data.split(|b| *b == b'\n') {
        if line.len() > 64 * 1024 {
            return Err(anyhow!(crate::l10n::tr(TOO_LONG)));
        }
        let line = std::str::from_utf8(line).map_err(|_| anyhow!(crate::l10n::tr(UNREADABLE)))?;
        if line.chars().all(|c| matches!(c, ' ' | '\t' | '\r')) {
            continue;
        }
        if segments.len() >= 20_000 {
            return Err(anyhow!(crate::l10n::tr(TOO_LONG)));
        }
        let object: Map<String, Value> = serde_json::from_str(line).map_err(|_| anyhow!(crate::l10n::tr(UNREADABLE)))?;
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        let shape_ok = keys == ["end", "start", "text"] || keys == ["end", "language", "p", "start", "text"];
        let start = object.get("start").filter(|v| v.is_i64()).and_then(Value::as_i64);
        let end = object.get("end").filter(|v| v.is_i64()).and_then(Value::as_i64);
        let text = object.get("text").and_then(Value::as_str);
        let extras_ok = object.get("p").is_none_or(|p| p.is_null() || p.as_f64().is_some_and(|p| (0.0..=1.0).contains(&p)))
            && object
                .get("language")
                .is_none_or(|l| l.is_null() || l.as_str().is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase())));
        let (Some(start), Some(end), Some(text)) = (start, end, text) else {
            return Err(anyhow!(crate::l10n::tr(UNREADABLE)));
        };
        if !shape_ok || !extras_ok {
            return Err(anyhow!(crate::l10n::tr(UNREADABLE)));
        }
        if start < previous_start || end < start {
            return Err(anyhow!(crate::l10n::tr(UNREADABLE)));
        }
        previous_start = start;
        let trimmed = text.trim();
        if !trimmed.is_empty() && trimmed.to_lowercase() != "[blank_audio]" {
            text_bytes += trimmed.len() + usize::from(has_text);
            has_text = true;
            if text_bytes > 2 * 1024 * 1024 {
                return Err(anyhow!(crate::l10n::tr(TOO_LONG)));
            }
        }
        segments.push(WhisperSegment { start, end, text: text.to_string() });
    }
    if !has_text {
        return Err(anyhow!(crate::l10n::tr(NO_SPEECH)));
    }
    Ok(segments)
}

// MARK: - Files and identities

/// Byte count and lowercase SHA-256 of a file.
pub fn file_identity(path: &Path) -> Result<(i64, String)> {
    let len = std::fs::metadata(path)?.len();
    let digest = crate::ingest::sha256_file(path)?;
    Ok((i64::try_from(len)?, crate::ingest::sha256_hex(&digest)))
}

/// [`file_identity`] for large, rarely changing files (Whisper models, FFmpeg), cached by
/// path, size and modification time.
fn cached_identity(path: &Path) -> Result<(i64, String)> {
    type Key = (PathBuf, u64, Option<SystemTime>);
    static CACHE: OnceLock<Mutex<HashMap<Key, (i64, String)>>> = OnceLock::new();
    let meta = std::fs::metadata(path)?;
    let key = (path.to_path_buf(), meta.len(), meta.modified().ok());
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return Ok(hit);
    }
    let identity = file_identity(path)?;
    if let Ok(mut c) = cache.lock() {
        c.insert(key, identity.clone());
    }
    Ok(identity)
}

/// The profile of SwiftUI's memo link for `photo`, when the link currently names `memo`
/// (after a photo rename the memo follows the photo's stem).
pub fn swift_association_profile(photo: &Path, memo: &Path) -> Option<String> {
    let (link, linked_memo) = crate::sidecar_ownership::voice_memo_link(photo).ok()??;
    (linked_memo.file_name() == memo.file_name()).then(|| link.profile_identifier.trim().to_string())
}

/// The association profile a new transcript names: SwiftUI's link when there is one, else
/// its only profile, so the record is valid once SwiftUI links the memo.
pub fn association_profile(photo: &Path, memo: &Path) -> String {
    swift_association_profile(photo, memo).unwrap_or_else(|| DEFAULT_ASSOCIATION_PROFILE.to_string())
}

// MARK: - Records

/// Who produced a transcript and with what.
pub enum TranscriptSource {
    Whisper(WhisperProvenance),
    AppleSpeech { locale: String, text: String },
    /// Carried over from an older Rust record (text and language only).
    Migrated { language: String, text: String, generated_at: String },
}

/// A complete SwiftUI record for `photo`'s `memo` (identity measured before transcription).
pub fn build_record(
    photo: &Path,
    memo: &Path,
    memo_identity: &(i64, String),
    profile: &str,
    source: TranscriptSource,
) -> Result<VoiceMemoTranscriptRecord> {
    let name = |p: &Path| p.file_name().and_then(|n| n.to_str()).map(str::to_string).ok_or_else(|| anyhow!("invalid file name"));
    let (locale, provider, provider_model, text, generated_at, provenance) = match source {
        TranscriptSource::Whisper(p) => {
            let text = p.editable_text();
            let value = serde_json::to_value(&p)?;
            (p.requested_language.clone(), WHISPER_PROVIDER.to_string(), p.model_identifier.clone(), text, metadata_sidecar::iso8601_now(), Some(value))
        }
        TranscriptSource::AppleSpeech { locale, text } => {
            (locale, APPLE_PROVIDER.into(), APPLE_PROVIDER_MODEL.into(), text.trim().to_string(), metadata_sidecar::iso8601_now(), None)
        }
        TranscriptSource::Migrated { language, text, generated_at } => {
            (language, MIGRATED_PROVIDER.into(), MIGRATED_PROVIDER_MODEL.into(), text.trim().to_string(), generated_at, None)
        }
    };
    let record = VoiceMemoTranscriptRecord {
        schema_version: 1,
        source_image_filename: name(photo)?,
        source_memo_filename: name(memo)?,
        memo_byte_count: memo_identity.0,
        memo_sha256: memo_identity.1.clone(),
        association_profile_identifier: profile.to_string(),
        locale_identifier: locale,
        provider,
        provider_model,
        generated_at,
        generated_text: text.clone(),
        reviewed_text: text,
        whisper_provenance: provenance,
        extra: Map::new(),
    };
    validate_record_json(&serde_json::to_value(&record)?).map_err(|e| anyhow!("Transcript not saved: {e}"))?;
    Ok(record)
}

/// Whether an existing record holds a review the user made (edited text for this exact memo).
fn has_user_review(existing: &VoiceMemoTranscriptRecord, memo_sha256: &str) -> bool {
    existing.memo_sha256.eq_ignore_ascii_case(memo_sha256)
        && existing.reviewed_text.trim() != existing.generated_text.trim()
}

/// Saves `record` as the photo's `voiceMemoTranscript`. An existing sidecar keeps its
/// `lastModified` (SwiftUI saves transcripts as an extension update), and a reviewed
/// transcript for the same memo is never replaced.
pub fn save_record(photo: &Path, record: VoiceMemoTranscriptRecord) -> Result<()> {
    validate_record_json(&serde_json::to_value(&record)?).map_err(|e| anyhow!("Transcript not saved: {e}"))?;
    metadata_sidecar::modify_extension(photo, |sidecar| {
        if sidecar.voice_memo_transcript.as_ref().is_some_and(|e| has_user_review(e, &record.memo_sha256)) {
            return Err(anyhow!(crate::l10n::tr(REVIEWED_KEPT)));
        }
        sidecar.voice_memo_transcript = Some(record);
        Ok(())
    })
    .map_err(|e| anyhow!("{e}"))?
}

/// The saved transcript record, if any.
pub fn load_record(photo: &Path) -> Option<VoiceMemoTranscriptRecord> {
    metadata_sidecar::load(photo).ok().flatten()?.voice_memo_transcript
}

/// The reviewed text of the saved transcript for exactly this memo revision.
pub fn reviewed_text_for(photo: &Path, memo_sha256: Option<&str>) -> Option<String> {
    let record = load_record(photo)?;
    if memo_sha256.is_some_and(|sha| !record.memo_sha256.eq_ignore_ascii_case(sha)) {
        return None;
    }
    Some(record.reviewed_text.trim().to_string()).filter(|t| !t.is_empty())
}

// MARK: - Legacy Rust records

/// Copies a transcript from an older Rust `.photo_metadata/<photo>.voice_memo.json` into the
/// sidecar, once: only when the sidecar has none and the recorded WAV still matches its
/// SHA-256. The old file is never changed or deleted. Returns whether a record was written.
pub fn migrate_legacy_transcript(photo: &Path) -> Result<bool> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Legacy {
        audio_file_name: String,
        audio_sha256: String,
        transcript: Option<String>,
        language: Option<String>,
        transcribed_at_utc: Option<String>,
    }
    let Some(path) = crate::voice_memo::voice_memo_record_path(photo) else {
        return Ok(false);
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(false);
    };
    let legacy: Legacy = serde_json::from_slice(&bytes)?;
    let text = legacy.transcript.unwrap_or_default();
    if text.trim().is_empty() || load_record(photo).is_some() {
        return Ok(false);
    }
    let audio = Path::new(&legacy.audio_file_name);
    let single = audio.components().count() == 1 && matches!(audio.components().next(), Some(std::path::Component::Normal(_)));
    let Some(memo) = photo.parent().filter(|_| single).map(|d| d.join(audio)) else {
        return Ok(false);
    };
    let Ok(identity) = file_identity(&memo) else {
        return Ok(false);
    };
    if !identity.1.eq_ignore_ascii_case(legacy.audio_sha256.trim()) {
        return Ok(false);
    }
    let language = legacy
        .language
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "auto".to_string());
    let generated_at = legacy
        .transcribed_at_utc
        .as_deref()
        .and_then(metadata_sidecar::parse_iso8601)
        .map(metadata_sidecar::iso8601)
        .unwrap_or_else(metadata_sidecar::iso8601_now);
    let profile = association_profile(photo, &memo);
    let record = build_record(photo, &memo, &identity, &profile, TranscriptSource::Migrated { language, text, generated_at })?;
    save_record(photo, record)?;
    Ok(true)
}

// MARK: - Transcription

/// The FFmpeg arguments of SwiftUI's `FFmpegWhisperJobRunner.arguments` with absolute paths.
/// `attributed` is SwiftUI's bundled runtime, which also takes `translate` and `max_len`; a
/// custom FFmpeg gets only the options upstream FFmpeg 8 knows (plus `translate` when on).
pub fn whisper_json_args(
    backend: &crate::dictation::FfmpegWhisperBackend,
    wav: &Path,
    out_json: &Path,
    attributed: bool,
) -> Vec<String> {
    let esc = crate::voice_memo::escape_ffmpeg_filter_path;
    let language = if is_valid_language(&backend.language) { backend.language.as_str() } else { "auto" };
    let mut filter = format!("whisper=model={}:language={language}:use_gpu={}", esc(&backend.model), backend.use_gpu);
    if attributed || backend.translate {
        filter.push_str(&format!(":translate={}", backend.translate));
    }
    filter.push_str(":queue=25s");
    if let Some(vad) = &backend.vad_model {
        filter.push_str(&format!(
            ":vad_model={}:vad_threshold=0.35:vad_min_speech_duration=0.25:vad_min_silence_duration=0.5",
            esc(vad)
        ));
    }
    if attributed {
        filter.push_str(":max_len=0");
    }
    filter.push_str(&format!(":destination={}:format=json", esc(out_json)));
    [
        "-hide_banner", "-nostdin", "-xerror", "-loglevel", "error", "-protocol_whitelist", "file",
        "-format_whitelist", "wav", "-f", "wav", "-i",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([wav.to_string_lossy().into_owned()])
    .chain(["-map", "0:a:0", "-vn", "-sn", "-dn", "-af"].iter().map(|s| s.to_string()))
    .chain([filter, "-f".into(), "null".into(), "-".into()])
    .collect()
}

/// The SHA-256 the bundled runtime's `whisper-runtime.json` pins for the FFmpeg beside it.
fn bundled_executable_pin(ffmpeg: &Path) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Manifest {
        #[serde(rename = "executableSHA256")]
        executable_sha256: String,
    }
    let manifest: Manifest = serde_json::from_slice(&std::fs::read(ffmpeg.parent()?.join("whisper-runtime.json")).ok()?).ok()?;
    Some(manifest.executable_sha256.to_ascii_lowercase())
}

/// SwiftUI's artifact identifiers: `bundled-sha256:<pin>` / the catalog model id when the files
/// match the bundled pins, `custom-unverified-sha256:<sha>` otherwise.
pub fn artifact_identifiers(
    managed: bool,
    executable_pin: Option<&str>,
    executable_sha: &str,
    catalog_model_id: &str,
    model_identity: &(i64, String),
) -> (String, String) {
    let build = match executable_pin {
        Some(pin) if managed && pin == executable_sha => format!("bundled-sha256:{pin}"),
        _ => format!("custom-unverified-sha256:{executable_sha}"),
    };
    let catalog = crate::dictation::whisper_model(catalog_model_id);
    let pinned = WHISPER_MODEL_PINS.iter().find(|(id, _)| *id == catalog_model_id).map(|(_, sha)| *sha);
    let model = match (catalog, pinned) {
        (Some(m), Some(sha))
            if managed && sha == model_identity.1 && i64::try_from(m.byte_count).ok() == Some(model_identity.0) =>
        {
            m.id.to_string()
        }
        _ => format!("custom-unverified-sha256:{}", model_identity.1),
    };
    (build, model)
}

/// Runs FFmpeg Whisper on `wav` with JSON output and returns the provenance SwiftUI stores.
fn transcribe_whisper(settings: &crate::dictation::DictationSettings, wav: &Path, cancel: &AtomicBool) -> Result<WhisperProvenance> {
    use crate::dictation::ProviderChoice;
    let backend = crate::dictation::ffmpeg_backend(settings).map_err(|p| anyhow!(p.message()))?;
    let managed = settings.provider() == ProviderChoice::Whisper;
    let executable = cached_identity(&backend.ffmpeg)?;
    let model = cached_identity(&backend.model)?;
    let pin = if managed { bundled_executable_pin(&backend.ffmpeg) } else { None };
    let attributed = pin.as_deref() == Some(executable.1.as_str());
    let (build_identifier, model_identifier) =
        artifact_identifiers(managed, pin.as_deref(), &executable.1, &settings.whisper_model_id, &model);

    let Some(_lease) = crate::dictation::begin_transcription() else {
        return Err(anyhow!(crate::dictation::BUSY_MESSAGE));
    };
    let workspace = crate::dictation::create_workspace(&crate::dictation::real_temp_dir())?;
    let out_json = workspace.join("output.json");
    let result = (|| -> Result<Vec<WhisperSegment>> {
        let mut child = Command::new(&backend.ffmpeg)
            .args(whisper_json_args(&backend, wav, &out_json, attributed))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| anyhow!(tr!("Could not start FFmpeg (%@): %@", backend.ffmpeg.display(), e)))?;
        let stderr = child.stderr.take();
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = stderr {
                use std::io::Read;
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(anyhow!(tr!("Transcription cancelled.")));
            }
            match child.try_wait()? {
                Some(status) => break status,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let stderr = reader.join().unwrap_or_default();
        if !status.success() {
            let tail: Vec<&str> = stderr.lines().rev().take(3).collect();
            return Err(anyhow!(tr!(
                "FFmpeg Whisper failed: %@",
                tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
            )));
        }
        parse_whisper_json(&std::fs::read(&out_json).unwrap_or_default())
    })();
    crate::dictation::remove_workspace(&workspace);
    let segments = result?;
    let provenance = WhisperProvenance {
        schema_version: if backend.translate { 2 } else { 1 },
        build_identifier,
        executable_sha256: executable.1,
        executable_byte_count: executable.0,
        model_identifier,
        model_sha256: model.1,
        model_byte_count: model.0,
        requested_language: if is_valid_language(&backend.language) { backend.language.clone() } else { "auto".into() },
        use_gpu: backend.use_gpu,
        translate: backend.translate,
        segments,
    };
    provenance.validate().map_err(|e| anyhow!(tr!("Transcript not saved: %@", e)))?;
    Ok(provenance)
}

/// Transcribes `memo` for `photo` with the provider chosen in Settings → Transcription (SwiftUI's
/// `voiceMemo.transcriptionProvider`) and saves a complete SwiftUI record in the photo's sidecar.
/// A reviewed transcript for the same memo is kept. Blocking; run off the UI thread.
pub fn transcribe_and_save(photo: &Path, memo: &Path, cancel: &AtomicBool) -> Result<VoiceMemoTranscriptRecord> {
    let settings = crate::dictation::DictationSettings::load();
    let before = file_identity(memo)?;
    if load_record(photo).is_some_and(|e| has_user_review(&e, &before.1)) {
        return Err(anyhow!(crate::l10n::tr(REVIEWED_KEPT)));
    }
    let source = match settings.provider() {
        #[cfg(target_os = "macos")]
        crate::dictation::ProviderChoice::AppleSpeech => {
            use crate::dictation::TranscriptionBackend;
            let backend = crate::apple_speech::AppleSpeechBackend { locale: settings.apple_locale.clone() };
            let text = backend.transcribe(memo, &crate::dictation::real_temp_dir(), cancel)?;
            if cancel.load(Ordering::Relaxed) {
                return Err(anyhow!(tr!("Transcription cancelled.")));
            }
            if text.trim().is_empty() {
                return Err(anyhow!(crate::l10n::tr(APPLE_NO_SPEECH)));
            }
            TranscriptSource::AppleSpeech { locale: settings.apple_locale.clone(), text }
        }
        _ => TranscriptSource::Whisper(transcribe_whisper(&settings, memo, cancel)?),
    };
    if file_identity(memo)? != before {
        return Err(anyhow!(crate::l10n::tr(MEMO_CHANGED)));
    }
    let record = build_record(photo, memo, &before, &association_profile(photo, memo), source)?;
    save_record(photo, record.clone())?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_messages_are_translated() {
        let missing = crate::settings_window::untranslated_keys([
            NO_SPEECH,
            APPLE_NO_SPEECH,
            REVIEWED_KEPT,
            MEMO_CHANGED,
            "Transcription returned a result the app couldn't read. Try again; if it keeps failing, remove and download the model again in Settings → Transcription. If you chose custom files, check that they're compatible.",
            "The transcript was too long to use. Try a shorter voice memo.",
        ]);
        assert!(missing.is_empty(), "untranslated:\n{}", missing.join("\n"));
    }
    use crate::metadata_sidecar::tests::{SWIFT_FIXTURE, temp_folder};

    const SHA_A: &str = "57493a4a62519e5479d7ad4a3d7ff00f57766da9fcd04e5e814f69675e331d9c";
    const SHA_B: &str = "a0fc1555f5bd51044b0ea88bb9b7891e1ee331a8087eddb0afc3a05839db48ab";

    fn provenance(segments: &[(i64, i64, &str)]) -> WhisperProvenance {
        WhisperProvenance {
            schema_version: 1,
            build_identifier: format!("bundled-sha256:{SHA_A}"),
            executable_sha256: SHA_A.into(),
            executable_byte_count: 52_000_000,
            model_identifier: "nb-small".into(),
            model_sha256: SHA_B.into(),
            model_byte_count: 487_601_984,
            requested_language: "no".into(),
            use_gpu: true,
            translate: false,
            segments: segments.iter().map(|(s, e, t)| WhisperSegment { start: *s, end: *e, text: t.to_string() }).collect(),
        }
    }

    fn write_memo(folder: &Path, name: &str, bytes: &[u8]) -> (PathBuf, (i64, String)) {
        let memo = folder.join(name);
        std::fs::write(&memo, bytes).unwrap();
        let identity = file_identity(&memo).unwrap();
        (memo, identity)
    }

    #[test]
    fn swiftui_fixture_records_pass_the_oracle_and_tampering_fails() {
        let sidecar: Value = serde_json::from_str(SWIFT_FIXTURE).unwrap();
        // The fixture says FFmpeg Whisper without provenance: SwiftUI rejects it.
        let mut record = sidecar["voiceMemoTranscript"].clone();
        assert!(validate_record_json(&record).is_err());
        record["provider"] = Value::from(APPLE_PROVIDER);
        record["providerModel"] = Value::from(APPLE_PROVIDER_MODEL);
        assert_eq!(validate_record_json(&record), Ok(()));

        let cases: Vec<(&str, Value)> = vec![
            ("schemaVersion", Value::from(0)),
            ("schemaVersion", Value::from(2)),
            ("memoSHA256", Value::from(SHA_A.to_uppercase())),
            ("memoSHA256", Value::from("abc")),
            ("memoByteCount", Value::from(-1)),
            ("localeIdentifier", Value::from("  ")),
            ("generatedText", Value::from("")),
            ("generatedAt", Value::from("2026-10-04T18:15:59.123Z")),
            ("generatedAt", Value::from("yesterday")),
        ];
        for (key, bad) in cases {
            let mut broken = record.clone();
            broken[key] = bad.clone();
            assert!(validate_record_json(&broken).is_err(), "{key} = {bad} should fail");
        }
        let mut missing = record.clone();
        missing.as_object_mut().unwrap().remove("reviewedText");
        assert!(validate_record_json(&missing).is_err());
    }

    #[test]
    fn whisper_records_are_complete_and_match_their_provenance() {
        let folder = temp_folder("vm-whisper");
        let photo = folder.join("DSC1.JPG");
        let (memo, identity) = write_memo(&folder, "DSC1.WAV", b"RIFF fake wav");
        let p = provenance(&[(0, 1200, " Dette er "), (1200, 1800, "[BLANK_AUDIO]"), (1800, 2600, "bilde to. ")]);
        let record = build_record(&photo, &memo, &identity, DEFAULT_ASSOCIATION_PROFILE, TranscriptSource::Whisper(p.clone())).unwrap();
        assert_eq!(record.generated_text, "Dette er bilde to.");
        assert_eq!(record.reviewed_text, record.generated_text);
        assert_eq!(record.provider, WHISPER_PROVIDER);
        assert_eq!(record.provider_model, "nb-small");
        assert_eq!(record.locale_identifier, "no");
        assert_eq!(record.source_memo_filename, "DSC1.WAV");
        assert_eq!(record.memo_byte_count, 13);
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(validate_record_json(&json), Ok(()));
        let keys: Vec<&String> = json["whisperProvenance"].as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 11);
        assert_eq!(json["whisperProvenance"]["useGPU"], true);
        assert!(json["whisperProvenance"].get("executableSHA256").is_some());

        // Every provenance rule the decoder enforces.
        let bad: Vec<Box<dyn Fn(&mut Value)>> = vec![
            Box::new(|v| v["whisperProvenance"]["schemaVersion"] = Value::from(2)),
            Box::new(|v| v["whisperProvenance"]["translate"] = Value::from(true)),
            Box::new(|v| v["whisperProvenance"]["extra"] = Value::from(1)),
            Box::new(|v| v["whisperProvenance"]["segments"] = Value::Array(vec![])),
            Box::new(|v| v["whisperProvenance"]["segments"][0]["p"] = Value::from(0.5)),
            Box::new(|v| v["whisperProvenance"]["segments"][1]["start"] = Value::from(-5)),
            Box::new(|v| v["whisperProvenance"]["modelSHA256"] = Value::from("00")),
            Box::new(|v| v["whisperProvenance"]["requestedLanguage"] = Value::from("nor")),
            Box::new(|v| v["whisperProvenance"]["executableByteCount"] = Value::from(0)),
            Box::new(|v| v["providerModel"] = Value::from("base")),
            Box::new(|v| v["localeIdentifier"] = Value::from("auto")),
            Box::new(|v| v["generatedText"] = Value::from("Edited")),
            Box::new(|v| {
                v.as_object_mut().unwrap().remove("whisperProvenance");
            }),
        ];
        for (i, tamper) in bad.iter().enumerate() {
            let mut broken = json.clone();
            tamper(&mut broken);
            assert!(validate_record_json(&broken).is_err(), "case {i} should fail");
        }
        // A reviewed text may differ from the generated one.
        let mut reviewed = json.clone();
        reviewed["reviewedText"] = Value::from("Dette er bilde to, redigert.");
        assert_eq!(validate_record_json(&reviewed), Ok(()));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn translated_whisper_records_use_schema_two() {
        let mut p = provenance(&[(0, 900, "This is picture two.")]);
        p.translate = true;
        assert!(p.validate().is_err());
        p.schema_version = 2;
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn apple_speech_records_use_swiftui_provider_strings() {
        let folder = temp_folder("vm-apple");
        let photo = folder.join("DSC2.ARW");
        let (memo, identity) = write_memo(&folder, "DSC2.WAV", b"RIFF other");
        let source = TranscriptSource::AppleSpeech { locale: "nb_NO".into(), text: " Kari Hansen i duell. ".into() };
        let record = build_record(&photo, &memo, &identity, DEFAULT_ASSOCIATION_PROFILE, source).unwrap();
        assert_eq!(record.provider, "Apple on-device speech");
        assert_eq!(record.provider_model, "System managed; exact version unavailable");
        assert_eq!(record.locale_identifier, "nb_NO");
        assert_eq!(record.generated_text, "Kari Hansen i duell.");
        assert!(record.whisper_provenance.is_none());
        assert_eq!(validate_record_json(&serde_json::to_value(&record).unwrap()), Ok(()));
        // Empty speech never produces a record.
        let empty = TranscriptSource::AppleSpeech { locale: "nb_NO".into(), text: "  ".into() };
        assert!(build_record(&photo, &memo, &identity, DEFAULT_ASSOCIATION_PROFILE, empty).is_err());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn transcripts_still_verify_after_a_swiftui_rename() {
        let folder = temp_folder("vm-renamed");
        let photo = folder.join("DSC4.JPG");
        std::fs::write(&photo, b"jpeg").unwrap();
        let (memo, identity) = write_memo(&folder, "DSC4.WAV", b"RIFF renamed");
        std::fs::write(
            folder.join(".DSC4.JPG.voice-memo.json"),
            r#"{"schemaVersion":2,"profileIdentifier":"sony-dual-card-exact-capture-v1","imageFilename":"DSC4.JPG","memoFilename":"DSC4.WAV"}"#,
        )
        .unwrap();
        let source = TranscriptSource::AppleSpeech { locale: "nb_NO".into(), text: "Mål i andre omgang.".into() };
        let record = build_record(&photo, &memo, &identity, &association_profile(&photo, &memo), source).unwrap();
        save_record(&photo, record).unwrap();

        // What SwiftUI's rename moves: photo, memo (new stem), link record and metadata sidecar.
        let renamed = folder.join("Goal.JPG");
        let sidecars = folder.join(metadata_sidecar::DIRECTORY_NAME);
        for (from, to) in [
            (photo.clone(), renamed.clone()),
            (memo, folder.join("Goal.WAV")),
            (folder.join(".DSC4.JPG.voice-memo.json"), folder.join(".Goal.JPG.voice-memo.json")),
            (sidecars.join("DSC4.JPG.meta.json"), sidecars.join("Goal.JPG.meta.json")),
        ] {
            std::fs::rename(from, to).unwrap();
        }
        let moved = sidecars.join("Goal.JPG.meta.json");
        let mut json: Value = serde_json::from_slice(&std::fs::read(&moved).unwrap()).unwrap();
        json["sourceFile"] = Value::from("Goal.JPG");
        std::fs::write(&moved, serde_json::to_vec(&json).unwrap()).unwrap();
        let context = crate::templates::load_voice_memo_transcript_for_photo(&renamed).unwrap();
        assert_eq!(context.reviewed_text, "Mål i andre omgang.");
        assert_eq!(context.source_memo_filename.as_deref(), Some("Goal.WAV"));
        assert_eq!(swift_association_profile(&renamed, &folder.join("Goal.WAV")).as_deref(), Some("sony-dual-card-exact-capture-v1"));

        // A changed memo is still caught through the link.
        std::fs::write(folder.join("Goal.WAV"), b"RIFF edited").unwrap();
        assert!(crate::templates::load_voice_memo_transcript_for_photo(&renamed).is_err());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn whisper_json_parser_follows_swiftui() {
        let ndjson = b"{\"start\":0,\"end\":1200,\"text\":\" Dette er\"}\n\n{\"start\":1200,\"end\":1500,\"text\":\"[BLANK_AUDIO]\",\"p\":0.91,\"language\":\"no\"}\r\n{\"start\":1200,\"end\":2600,\"text\":\"bilde to.\",\"p\":null,\"language\":null}\n";
        let segments = parse_whisper_json(ndjson).unwrap();
        assert_eq!(segments.len(), 3);
        assert_eq!(editable_text(&segments), "Dette er bilde to.");
        for bad in [
            &b"{\"start\":0,\"end\":1,\"text\":\"a\",\"p\":0.5}\n"[..],
            b"{\"start\":0.5,\"end\":1,\"text\":\"a\"}\n",
            b"{\"start\":10,\"end\":20,\"text\":\"a\"}\n{\"start\":5,\"end\":30,\"text\":\"b\"}\n",
            b"{\"start\":10,\"end\":5,\"text\":\"a\"}\n",
            b"not json\n",
        ] {
            assert!(parse_whisper_json(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        let silence = parse_whisper_json(b"{\"start\":0,\"end\":1,\"text\":\" [blank_audio] \"}\n").unwrap_err();
        assert_eq!(silence.to_string(), NO_SPEECH);
    }

    #[test]
    fn artifact_identifiers_follow_admission() {
        let model = (487_601_984, "a0fc1555f5bd51044b0ea88bb9b7891e1ee331a8087eddb0afc3a05839db48ab".to_string());
        let (build, id) = artifact_identifiers(true, Some(SHA_A), SHA_A, "nb-small", &model);
        assert_eq!(build, format!("bundled-sha256:{SHA_A}"));
        assert_eq!(id, "nb-small");
        let (build, id) = artifact_identifiers(true, Some(SHA_B), SHA_A, "small", &model);
        assert_eq!(build, format!("custom-unverified-sha256:{SHA_A}"));
        assert_eq!(id, format!("custom-unverified-sha256:{}", model.1));
        let (_, id) = artifact_identifiers(false, None, SHA_A, "nb-small", &model);
        assert!(id.starts_with("custom-unverified-sha256:"));
    }

    #[test]
    fn whisper_args_match_the_job_runner() {
        let backend = crate::dictation::FfmpegWhisperBackend {
            ffmpeg: "/opt/ffmpeg".into(),
            model: "/m/ggml-nb-small.bin".into(),
            vad_model: Some("/m/vad.bin".into()),
            language: "no".into(),
            use_gpu: false,
            translate: false,
        };
        let args = whisper_json_args(&backend, Path::new("/memo.wav"), Path::new("/w/output.json"), true);
        let filter = &args[args.iter().position(|a| a == "-af").unwrap() + 1];
        assert_eq!(
            filter,
            "whisper=model=/m/ggml-nb-small.bin:language=no:use_gpu=false:translate=false:queue=25s:vad_model=/m/vad.bin:vad_threshold=0.35:vad_min_speech_duration=0.25:vad_min_silence_duration=0.5:max_len=0:destination=/w/output.json:format=json"
        );
        assert!(args.windows(2).any(|w| w == ["-format_whitelist", "wav"]));
        let custom = whisper_json_args(&backend, Path::new("/memo.wav"), Path::new("/w/output.json"), false);
        let filter = &custom[custom.iter().position(|a| a == "-af").unwrap() + 1];
        assert!(!filter.contains("max_len") && !filter.contains("translate"));
    }

    #[test]
    fn saves_keep_last_modified_and_never_replace_a_review() {
        let folder = temp_folder("vm-save");
        let photo = folder.join("IMG_1.jpg");
        std::fs::write(metadata_sidecar::sidecar_path(&photo).unwrap(), SWIFT_FIXTURE).unwrap();
        let (memo, identity) = write_memo(&folder, "IMG_1.WAV", b"RIFF memo");
        let p = provenance(&[(0, 800, "Første tekst.")]);
        let record = build_record(&photo, &memo, &identity, DEFAULT_ASSOCIATION_PROFILE, TranscriptSource::Whisper(p)).unwrap();
        save_record(&photo, record).unwrap();
        let sidecar = metadata_sidecar::load(&photo).unwrap().unwrap();
        assert_eq!(sidecar.last_modified.as_deref(), Some("2026-12-18T00:25:42Z"));
        assert!(sidecar.pending_changes, "other keys untouched");
        let written: Value = serde_json::from_slice(&std::fs::read(metadata_sidecar::sidecar_path(&photo).unwrap()).unwrap()).unwrap();
        assert_eq!(validate_record_json(&written["voiceMemoTranscript"]), Ok(()));
        assert_eq!(written["someFutureKey"], "kept");

        // The user reviews it (in SwiftUI); a new run must not replace the review.
        metadata_sidecar::modify_extension(&photo, |s| {
            s.voice_memo_transcript.as_mut().unwrap().reviewed_text = "Redigert tekst.".into();
        })
        .unwrap();
        let again = build_record(&photo, &memo, &identity, DEFAULT_ASSOCIATION_PROFILE, TranscriptSource::Whisper(provenance(&[(0, 800, "Ny.")]))).unwrap();
        assert_eq!(save_record(&photo, again).unwrap_err().to_string(), REVIEWED_KEPT);
        assert_eq!(reviewed_text_for(&photo, Some(&identity.1)).as_deref(), Some("Redigert tekst."));
        assert_eq!(reviewed_text_for(&photo, Some(SHA_B)), None, "another memo revision");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn swift_association_profiles_follow_the_photo_after_rename() {
        let folder = temp_folder("vm-assoc");
        let photo = folder.join("Renamed.JPG");
        let memo = folder.join("Renamed.WAV");
        std::fs::write(
            folder.join(".Renamed.JPG.voice-memo.json"),
            r#"{"schemaVersion":2,"profileIdentifier":"custom-profile","imageFilename":"DSC9.JPG","memoFilename":"DSC9.WAV"}"#,
        )
        .unwrap();
        assert_eq!(swift_association_profile(&photo, &memo).as_deref(), Some("custom-profile"));
        assert_eq!(swift_association_profile(&photo, &folder.join("Other.WAV")), None);
        assert_eq!(association_profile(&folder.join("X.JPG"), &memo), DEFAULT_ASSOCIATION_PROFILE);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn legacy_rust_transcripts_migrate_once_into_valid_records() {
        let folder = temp_folder("vm-migrate");
        let photo = folder.join("DSC3.JPG");
        std::fs::write(&photo, b"jpeg").unwrap();
        let (_memo, identity) = write_memo(&folder, "DSC3.WAV", b"RIFF legacy");
        let legacy_path = folder.join(metadata_sidecar::DIRECTORY_NAME).join("DSC3.JPG.voice_memo.json");
        let legacy = serde_json::json!({
            "schema_version": 1,
            "photo_file_name": "DSC3.JPG",
            "photo_sha256": SHA_B,
            "audio_file_name": "DSC3.WAV",
            "audio_sha256": identity.1,
            "associated_at_utc": "2026-11-01T10:00:00.123456+00:00",
            "transcript": "Gammel tekst.",
            "language": "no",
            "transcribed_at_utc": "2026-11-01T10:00:05.5+00:00"
        });
        std::fs::write(&legacy_path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert!(migrate_legacy_transcript(&photo).unwrap());
        let record = load_record(&photo).unwrap();
        assert_eq!(record.reviewed_text, "Gammel tekst.");
        assert_eq!(record.generated_at, "2026-11-01T10:00:05Z");
        assert_eq!(record.provider, MIGRATED_PROVIDER);
        assert_eq!(validate_record_json(&serde_json::to_value(&record).unwrap()), Ok(()));
        assert!(!migrate_legacy_transcript(&photo).unwrap(), "only once");
        assert!(legacy_path.exists(), "the old file stays");

        // A memo that changed since never migrates.
        let other = folder.join("DSC4.JPG");
        write_memo(&folder, "DSC4.WAV", b"RIFF changed");
        let mut stale = legacy.clone();
        stale["audio_file_name"] = Value::from("DSC4.WAV");
        std::fs::write(folder.join(metadata_sidecar::DIRECTORY_NAME).join("DSC4.JPG.voice_memo.json"), serde_json::to_vec(&stale).unwrap()).unwrap();
        assert!(!migrate_legacy_transcript(&other).unwrap());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
