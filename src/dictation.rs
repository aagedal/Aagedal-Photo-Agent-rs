//! Description dictation: the insertion rule, provider settings shared with SwiftUI, the
//! temporary recording workspace, the shared transcription busy guard and the transcription
//! backends.
//!
//! SwiftUI sources: `Models/DictationInsertion.swift`,
//! `ViewModels/DescriptionDictationModel.swift` (`DescriptionDictationStorage`),
//! `ViewModels/FFmpegWhisperSetupModel.swift` (provider choice and `voiceMemo.*` keys),
//! `ViewModels/ManagedWhisperSetupModel.swift` and `Services/WhisperModelDownloadService.swift`
//! (model catalog and `WhisperModels/ggml-<id>.bin`), `Models/FFmpegWhisperTranscriptProvenance.swift`
//! (`WhisperTranscriptionLanguage`) and `Services/FFmpegWhisperJobRunner.swift` (filter options).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow};

use crate::swift_defaults::SwiftDefaults;

// MARK: - Insertion

/// Characters that attach to the word before them, so no space goes in front of them.
const TRAILING_PUNCTUATION: [char; 12] = ['.', ',', ';', ':', '!', '?', ')', ']', '}', '»', '”', '’'];

/// `dictated`, trimmed, with a space before it when it would otherwise run into the previous
/// word, and a space after it when it would run into the next one (not before punctuation).
/// `selection` is in characters. Matches SwiftUI `DictationInsertion.spaced`.
pub fn spaced(dictated: &str, text: &str, selection: Range<usize>) -> String {
    let trimmed = dictated.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let count = text.chars().count();
    let start = selection.start.min(count);
    let end = selection.end.clamp(start, count);
    let before = (start > 0).then(|| text.chars().nth(start - 1)).flatten();
    let after = (end < count).then(|| text.chars().nth(end)).flatten();

    let mut result = String::with_capacity(trimmed.len() + 2);
    if before.is_some_and(|c| !c.is_whitespace()) {
        result.push(' ');
    }
    result.push_str(trimmed);
    if after.is_some_and(|c| !c.is_whitespace() && !TRAILING_PUNCTUATION.contains(&c)) {
        result.push(' ');
    }
    result
}

/// The description after inserting dictated text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictationEdit {
    pub text: String,
    /// The replaced character range in the old text.
    pub range: Range<usize>,
    /// The inserted text, spaces included.
    pub insertion: String,
    /// The caret after the insertion, in characters.
    pub caret: usize,
}

/// Replaces `selection` (characters) in `text` with the spaced dictation. `None` when the
/// dictation is empty.
pub fn insert(dictated: &str, text: &str, selection: Range<usize>) -> Option<DictationEdit> {
    let count = text.chars().count();
    let start = selection.start.min(count);
    let end = selection.end.clamp(start, count);
    let insertion = spaced(dictated, text, start..end);
    if insertion.is_empty() {
        return None;
    }
    let byte = |chars: usize| text.char_indices().nth(chars).map_or(text.len(), |(i, _)| i);
    let (start_byte, end_byte) = (byte(start), byte(end));
    let mut updated = String::with_capacity(text.len() + insertion.len());
    updated.push_str(&text[..start_byte]);
    updated.push_str(&insertion);
    updated.push_str(&text[end_byte..]);
    Some(DictationEdit {
        text: updated,
        range: start..end,
        caret: start + insertion.chars().count(),
        insertion,
    })
}

/// Where a dictation lands: the caret or selection captured when the mic was clicked, if the
/// description has not changed since, else the end. Matches SwiftUI
/// `insertDictatedDescription`.
pub fn insertion_selection(
    current: &str,
    original: &str,
    requested: Option<Range<usize>>,
) -> Range<usize> {
    let count = current.chars().count();
    match requested.filter(|_| current == original) {
        Some(range) => {
            let start = range.start.min(count);
            start..range.end.clamp(start, count)
        }
        None => count..count,
    }
}

// MARK: - Provider settings (SwiftUI `voiceMemo.*` defaults keys)

pub const PROVIDER_KEY: &str = "voiceMemo.transcriptionProvider";
pub const APPLE_SPEECH_LOCALE_KEY: &str = "voiceMemo.appleSpeech.localeIdentifier";
pub const WHISPER_LANGUAGE_KEY: &str = "voiceMemo.whisper.language";
pub const WHISPER_TRANSLATE_KEY: &str = "voiceMemo.whisper.translate";
pub const WHISPER_USE_GPU_KEY: &str = "voiceMemo.whisper.useGPU";
pub const WHISPER_USE_VAD_KEY: &str = "voiceMemo.whisper.useVAD";
pub const WHISPER_MODEL_KEY: &str = "voiceMemo.whisper.downloadableModel";

/// SwiftUI `VoiceMemoTranscriptionProviderChoice`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProviderChoice {
    AppleSpeech,
    Whisper,
    CustomWhisper,
}

impl ProviderChoice {
    pub const ALL: [ProviderChoice; 3] = [Self::AppleSpeech, Self::Whisper, Self::CustomWhisper];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::AppleSpeech => "appleSpeech",
            Self::Whisper => "whisper",
            Self::CustomWhisper => "customWhisper",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.raw_value() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::AppleSpeech => tr!("Apple Speech"),
            Self::Whisper => tr!("Whisper"),
            Self::CustomWhisper => tr!("Custom FFmpeg Whisper"),
        }
    }

    /// Apple Speech exists only on macOS.
    pub fn is_available(self) -> bool {
        self != Self::AppleSpeech || cfg!(target_os = "macos")
    }

    /// The providers this platform offers, in SwiftUI's order.
    pub fn available() -> Vec<ProviderChoice> {
        Self::ALL.into_iter().filter(|c| c.is_available()).collect()
    }
}

/// The dictation-relevant transcription settings, read from the SwiftUI defaults domain.
#[derive(Clone, Debug, PartialEq)]
pub struct DictationSettings {
    /// The stored choice. Use [`DictationSettings::provider`] for the one in effect.
    pub stored_provider: ProviderChoice,
    pub apple_locale: String,
    pub whisper_language: String,
    pub whisper_model_id: String,
    pub translate: bool,
    pub use_gpu: bool,
    pub use_vad: bool,
}

impl DictationSettings {
    pub fn load() -> Self {
        Self::from_defaults(crate::swift_defaults::shared(), &system_locale_identifier())
    }

    /// SwiftUI `FFmpegWhisperSetupModel.init` and `ManagedWhisperSetupModel.init`.
    pub fn from_defaults(defaults: &SwiftDefaults, system_locale: &str) -> Self {
        let apple_locale = defaults
            .string(APPLE_SPEECH_LOCALE_KEY)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| system_locale.to_string());
        let language = defaults
            .string(WHISPER_LANGUAGE_KEY)
            .filter(|l| is_valid_whisper_language(l))
            .unwrap_or_else(|| "auto".to_string());
        let saved_model = defaults.string(WHISPER_MODEL_KEY);
        let whisper_model_id = WHISPER_CATALOG
            .iter()
            .find(|m| Some(m.id) == saved_model.as_deref())
            .map_or("base", |m| m.id)
            .to_string();
        Self {
            stored_provider: defaults
                .string(PROVIDER_KEY)
                .and_then(|raw| ProviderChoice::from_raw_value(&raw))
                .unwrap_or(ProviderChoice::AppleSpeech),
            apple_locale,
            whisper_language: language,
            whisper_model_id,
            translate: defaults.bool(WHISPER_TRANSLATE_KEY).unwrap_or(false),
            use_gpu: defaults.bool(WHISPER_USE_GPU_KEY).unwrap_or(true),
            use_vad: defaults.bool(WHISPER_USE_VAD_KEY).unwrap_or(true),
        }
    }

    /// The provider in effect: a stored Apple Speech choice becomes Whisper where Apple Speech
    /// does not exist.
    pub fn provider(&self) -> ProviderChoice {
        if self.stored_provider.is_available() {
            self.stored_provider
        } else {
            ProviderChoice::Whisper
        }
    }

    pub fn whisper_model(&self) -> &'static WhisperModel {
        whisper_model(&self.whisper_model_id).unwrap_or(&WHISPER_CATALOG[1])
    }

    pub fn save_provider(defaults: &SwiftDefaults, choice: ProviderChoice) -> Result<()> {
        defaults.set_string(PROVIDER_KEY, choice.raw_value())
    }

    pub fn save_apple_locale(defaults: &SwiftDefaults, identifier: &str) -> Result<()> {
        let trimmed = identifier.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        defaults.set_string(APPLE_SPEECH_LOCALE_KEY, trimmed)
    }

    pub fn save_whisper_language(defaults: &SwiftDefaults, code: &str) -> Result<()> {
        let normalized: String = code.chars().take(16).collect::<String>().trim().to_lowercase();
        if !is_valid_whisper_language(&normalized) {
            return Ok(());
        }
        defaults.set_string(WHISPER_LANGUAGE_KEY, &normalized)
    }

    pub fn save_whisper_model(defaults: &SwiftDefaults, id: &str) -> Result<()> {
        if whisper_model(id).is_none() {
            return Ok(());
        }
        defaults.set_string(WHISPER_MODEL_KEY, id)
    }
}

/// The system locale as a Foundation identifier (`nb_NO`), like SwiftUI `Locale.current.identifier`.
pub fn system_locale_identifier() -> String {
    sys_locale::get_locale()
        .map(|l| l.replace('-', "_"))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "en_US".to_string())
}

/// Picks the supported locale for a requested one: an exact match, else the same language in
/// the same region, else the same language. Norwegian `no` and Bokmål `nb` count as one
/// language.
pub fn resolve_locale(requested: &str, supported: &[String]) -> Option<String> {
    fn parts(identifier: &str) -> (String, Option<String>) {
        let normalized = identifier.replace('-', "_");
        let mut split = normalized.split('_');
        let language = split.next().unwrap_or("").to_lowercase();
        let language = if language == "no" { "nb".to_string() } else { language };
        let region = split
            .find(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_alphabetic()))
            .map(|r| r.to_uppercase());
        (language, region)
    }
    let wanted = parts(requested);
    if wanted.0.is_empty() {
        return None;
    }
    if let Some(exact) = supported.iter().find(|s| parts(s) == wanted) {
        return Some(exact.clone());
    }
    supported
        .iter()
        .find(|s| parts(s).0 == wanted.0)
        .cloned()
}

// MARK: - Whisper languages

const WHISPER_LANGUAGE_NAMES: &str = "en:English|zh:Chinese|de:German|es:Spanish|ru:Russian|ko:Korean|fr:French|ja:Japanese|pt:Portuguese|tr:Turkish|pl:Polish|ca:Catalan|nl:Dutch|ar:Arabic|sv:Swedish|it:Italian|id:Indonesian|hi:Hindi|fi:Finnish|vi:Vietnamese|he:Hebrew|uk:Ukrainian|el:Greek|ms:Malay|cs:Czech|ro:Romanian|da:Danish|hu:Hungarian|ta:Tamil|no:Norwegian|th:Thai|ur:Urdu|hr:Croatian|bg:Bulgarian|lt:Lithuanian|la:Latin|mi:Maori|ml:Malayalam|cy:Welsh|sk:Slovak|te:Telugu|fa:Persian|lv:Latvian|bn:Bengali|sr:Serbian|az:Azerbaijani|sl:Slovenian|kn:Kannada|et:Estonian|mk:Macedonian|br:Breton|eu:Basque|is:Icelandic|hy:Armenian|ne:Nepali|mn:Mongolian|bs:Bosnian|kk:Kazakh|sq:Albanian|sw:Swahili|gl:Galician|mr:Marathi|pa:Punjabi|si:Sinhala|km:Khmer|sn:Shona|yo:Yoruba|so:Somali|af:Afrikaans|oc:Occitan|ka:Georgian|be:Belarusian|tg:Tajik|sd:Sindhi|gu:Gujarati|am:Amharic|yi:Yiddish|lo:Lao|uz:Uzbek|fo:Faroese|ht:Haitian Creole|ps:Pashto|tk:Turkmen|nn:Norwegian Nynorsk|mt:Maltese|sa:Sanskrit|lb:Luxembourgish|my:Myanmar|bo:Tibetan|tl:Tagalog|mg:Malagasy|as:Assamese|tt:Tatar|haw:Hawaiian|ln:Lingala|ha:Hausa|ba:Bashkir|jw:Javanese|su:Sundanese|yue:Cantonese";

/// SwiftUI `WhisperTranscriptionLanguage.options`: Detect Automatically, Norwegian and
/// Nynorsk, then every other language by title.
pub fn whisper_languages() -> Vec<(&'static str, &'static str)> {
    let mut languages: Vec<(&'static str, &'static str)> = WHISPER_LANGUAGE_NAMES
        .split('|')
        .filter_map(|entry| entry.split_once(':'))
        .collect();
    let preferred = ["no", "nn"];
    let mut options = vec![("auto", tr!("Detect Automatically"))];
    for code in preferred {
        if let Some(entry) = languages.iter().find(|(id, _)| *id == code) {
            options.push(*entry);
        }
    }
    languages.retain(|(id, _)| !preferred.contains(id));
    languages.sort_by(|a, b| a.1.cmp(b.1));
    options.extend(languages);
    options
}

pub fn whisper_language_title(code: &str) -> String {
    whisper_languages()
        .into_iter()
        .find(|(id, _)| *id == code)
        .map_or_else(|| code.to_string(), |(_, title)| title.to_string())
}

/// SwiftUI `WhisperTranscriptionLanguage.isValid`.
pub fn is_valid_whisper_language(code: &str) -> bool {
    code == "auto"
        || code == "haw"
        || code == "yue"
        || (code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase()))
}

// MARK: - Whisper models

/// SwiftUI `WhisperDownloadableModel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WhisperModel {
    pub id: &'static str,
    pub title: &'static str,
    pub byte_count: u64,
}

/// SwiftUI `WhisperDownloadableModel.catalog`.
pub const WHISPER_CATALOG: [WhisperModel; 9] = [
    WhisperModel { id: "tiny", title: "Tiny", byte_count: 77_691_713 },
    WhisperModel { id: "base", title: "Base", byte_count: 147_951_465 },
    WhisperModel { id: "small", title: "Small", byte_count: 487_601_967 },
    WhisperModel { id: "large-v3-turbo", title: "Turbo (Multilingual)", byte_count: 1_624_555_275 },
    WhisperModel { id: "large-v3", title: "Large v3 (Multilingual)", byte_count: 3_095_033_483 },
    WhisperModel { id: "nb-tiny", title: "Norwegian Tiny (NbAiLab)", byte_count: 77_691_730 },
    WhisperModel { id: "nb-small", title: "Norwegian Small (NbAiLab)", byte_count: 487_601_984 },
    WhisperModel { id: "nb-medium", title: "Norwegian Medium (NbAiLab)", byte_count: 1_533_763_076 },
    WhisperModel { id: "nb-large", title: "Norwegian Large (NbAiLab)", byte_count: 3_095_033_483 },
];

pub fn whisper_model(id: &str) -> Option<&'static WhisperModel> {
    WHISPER_CATALOG.iter().find(|m| m.id == id)
}

/// SwiftUI `WhisperModelDownloadService`'s folder, shared with the SwiftUI app.
pub fn whisper_models_dir() -> PathBuf {
    crate::app_paths::swift_app_support_dir().join("WhisperModels")
}

pub fn whisper_model_file_name(id: &str) -> String {
    format!("ggml-{id}.bin")
}

/// SwiftUI `WhisperModelDiscovery.matchesVariantHint`: tells NbAiLab files from standard ones
/// of the same size.
pub fn matches_variant_hint(model_id: &str, path: &str) -> bool {
    let lower = path.to_lowercase();
    let looks_norwegian =
        lower.contains("nb-whisper") || lower.contains("nb-") || lower.contains("nbailab");
    if model_id.starts_with("nb-") { looks_norwegian } else { !looks_norwegian }
}

/// The local file for a catalog model: `WhisperModels/ggml-<id>.bin` with the catalog's byte
/// count, else a same-size file another app keeps (read-only reuse, like SwiftUI).
pub fn installed_whisper_model(model: &WhisperModel) -> Option<PathBuf> {
    installed_whisper_model_in(model, &whisper_models_dir(), || {
        crate::voice_memo::discover_shared_whisper_models()
            .into_iter()
            .map(|m| (m.path, m.byte_count))
            .collect()
    })
}

fn installed_whisper_model_in(
    model: &WhisperModel,
    local_dir: &Path,
    shared: impl FnOnce() -> Vec<(PathBuf, u64)>,
) -> Option<PathBuf> {
    let local = local_dir.join(whisper_model_file_name(model.id));
    if std::fs::metadata(&local).is_ok_and(|m| m.is_file() && m.len() == model.byte_count) {
        return Some(local);
    }
    let same_size_models = WHISPER_CATALOG
        .iter()
        .filter(|m| m.byte_count == model.byte_count)
        .count();
    shared()
        .into_iter()
        .filter(|(_, bytes)| *bytes == model.byte_count)
        .find(|(path, _)| {
            same_size_models == 1 || matches_variant_hint(model.id, &path.to_string_lossy())
        })
        .map(|(path, _)| path)
}

/// The ids of catalog models available on this machine.
pub fn installed_whisper_model_ids() -> Vec<&'static str> {
    let local_dir = whisper_models_dir();
    let shared: Vec<(PathBuf, u64)> = crate::voice_memo::discover_shared_whisper_models()
        .into_iter()
        .map(|m| (m.path, m.byte_count))
        .collect();
    WHISPER_CATALOG
        .iter()
        .filter(|m| installed_whisper_model_in(m, &local_dir, || shared.clone()).is_some())
        .map(|m| m.id)
        .collect()
}

/// An FFmpeg build with the `whisper` filter and its Silero VAD model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhisperRuntime {
    pub ffmpeg: PathBuf,
    pub vad_model: Option<PathBuf>,
}

/// The FFmpeg Whisper runtime for the managed Whisper provider. SwiftUI bundles one
/// (`Resources/ffmpeg` plus `whisper-runtime.json` naming the VAD model). This looks next to
/// this executable's bundle first, then in an installed copy of the SwiftUI app (read-only,
/// never modified).
pub fn managed_whisper_runtime() -> Option<WhisperRuntime> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(macos_dir) = exe.parent()
    {
        dirs.push(macos_dir.join("../Resources"));
        dirs.push(macos_dir.to_path_buf());
    }
    if cfg!(target_os = "macos") {
        let bundle = "Aagedal Photo Agent.app/Contents/Resources";
        dirs.push(Path::new("/Applications").join(bundle));
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join("Applications").join(bundle));
        }
    }
    dirs.iter().find_map(|dir| runtime_in(dir))
}

fn runtime_in(dir: &Path) -> Option<WhisperRuntime> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Manifest {
        executable_byte_count: u64,
        vad_model_filename: Option<String>,
        vad_model_byte_count: Option<u64>,
    }
    let manifest: Manifest = std::fs::read(dir.join("whisper-runtime.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())?;
    let ffmpeg = dir.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    let ffmpeg_len = std::fs::metadata(&ffmpeg).ok().filter(|m| m.is_file())?.len();
    if ffmpeg_len != manifest.executable_byte_count {
        return None;
    }
    let vad_model = manifest
        .vad_model_filename
        .filter(|name| !name.contains('/') && !name.contains(".."))
        .map(|name| dir.join(name))
        .filter(|path| {
            std::fs::metadata(path).is_ok_and(|m| {
                m.is_file() && manifest.vad_model_byte_count.is_none_or(|n| n == m.len())
            })
        });
    let canonical = |p: PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
    Some(WhisperRuntime { ffmpeg: canonical(ffmpeg), vad_model: vad_model.map(canonical) })
}

// MARK: - Recording workspace (SwiftUI `DescriptionDictationStorage`)

/// `path` with every symlink resolved, or `path` when it cannot be resolved. Keeps the
/// `/private` prefix of macOS's `/var` and `/tmp`, which the Whisper runner needs because it
/// opens inputs without following symlinks.
pub fn real_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The system temporary folder with symlinks resolved.
pub fn real_temp_dir() -> PathBuf {
    real_path(&std::env::temp_dir())
}

/// Creates a private (0700) folder for one recording under the real path of `root`.
pub fn create_workspace(root: &Path) -> std::io::Result<PathBuf> {
    let base = real_path(root);
    let mut attempt = 0u32;
    loop {
        let dir = base.join(unique_name(attempt));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 16 => {
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

fn unique_name(attempt: u32) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("photo-agent-dictation-{}-{nanos:x}-{attempt}", std::process::id())
}

/// Teardown runs even after a cancel.
pub fn remove_workspace(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

// MARK: - Shared busy guard (SwiftUI `FFmpegWhisperSetupModel.beginTranscription`)

static TRANSCRIPTION_BUSY: AtomicBool = AtomicBool::new(false);

pub const BUSY_MESSAGE: &str =
    "Another transcription is already running. Wait for it to finish and try again.";

/// Held while a Whisper transcription runs. Voice memo transcriptions and dictation share it,
/// so only one FFmpeg Whisper job runs at a time.
pub struct TranscriptionLease(());

impl Drop for TranscriptionLease {
    fn drop(&mut self) {
        TRANSCRIPTION_BUSY.store(false, Ordering::Release);
    }
}

pub fn begin_transcription() -> Option<TranscriptionLease> {
    TRANSCRIPTION_BUSY
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .ok()
        .map(|_| TranscriptionLease(()))
}

// MARK: - Backends

/// Turns a 16 kHz mono WAV into text. Implementations block; run them off the UI thread.
/// `cancel` is polled; a cancelled run returns an empty string.
pub trait TranscriptionBackend: Send {
    fn transcribe(&self, wav: &Path, workspace: &Path, cancel: &AtomicBool) -> Result<String>;
}

/// FFmpeg's `whisper` filter, for both the managed Whisper and the custom FFmpeg provider.
#[derive(Clone, Debug, PartialEq)]
pub struct FfmpegWhisperBackend {
    pub ffmpeg: PathBuf,
    pub model: PathBuf,
    pub vad_model: Option<PathBuf>,
    pub language: String,
    pub use_gpu: bool,
    pub translate: bool,
}

impl FfmpegWhisperBackend {
    /// SwiftUI `FFmpegWhisperJobRunner`'s filter: a 25 s queue so phrases are not cut
    /// mid-word, and its VAD tuning. Text output instead of SwiftUI's JSON.
    pub fn args(&self, wav: &Path, out_txt: &Path) -> Vec<String> {
        let language = if is_valid_whisper_language(&self.language) {
            self.language.as_str()
        } else {
            "auto"
        };
        let esc = crate::voice_memo::escape_ffmpeg_filter_path;
        let mut filter = format!(
            "whisper=model={}:language={language}:use_gpu={}:queue=25s",
            esc(&self.model),
            self.use_gpu
        );
        if self.translate {
            filter.push_str(":translate=true");
        }
        if let Some(vad) = &self.vad_model {
            filter.push_str(&format!(
                ":vad_model={}:vad_threshold=0.35:vad_min_speech_duration=0.25:vad_min_silence_duration=0.5",
                esc(vad)
            ));
        }
        filter.push_str(&format!(":format=text:destination={}", esc(out_txt)));
        vec![
            "-hide_banner".into(),
            "-nostats".into(),
            "-nostdin".into(),
            "-i".into(),
            wav.to_string_lossy().into_owned(),
            "-af".into(),
            filter,
            "-f".into(),
            "null".into(),
            "-".into(),
        ]
    }
}

/// Joins Whisper's text segments into one paragraph.
pub fn normalize_transcript(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl TranscriptionBackend for FfmpegWhisperBackend {
    fn transcribe(&self, wav: &Path, workspace: &Path, cancel: &AtomicBool) -> Result<String> {
        let Some(_lease) = begin_transcription() else {
            return Err(anyhow!(BUSY_MESSAGE));
        };
        let out_txt = workspace.join("dictation.txt");
        let mut child = Command::new(&self.ffmpeg)
            .args(self.args(wav, &out_txt))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| anyhow!("Could not start FFmpeg ({}): {e}", self.ffmpeg.display()))?;
        let stderr = child.stderr.take();
        let stderr_reader = std::thread::spawn(move || {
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
                return Ok(String::new());
            }
            match child.try_wait()? {
                Some(status) => break status,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let stderr = stderr_reader.join().unwrap_or_default();
        if !status.success() {
            let tail: Vec<&str> = stderr.lines().rev().take(3).collect();
            return Err(anyhow!(
                "FFmpeg Whisper failed: {}",
                tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
            ));
        }
        let raw = std::fs::read_to_string(&out_txt).unwrap_or_default();
        Ok(normalize_transcript(&raw))
    }
}

/// Why the selected provider cannot record yet. The texts match SwiftUI's popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupProblem {
    /// Managed Whisper: the selected model is not on this machine.
    ModelMissing,
    /// Managed Whisper: no FFmpeg build with the whisper filter was found.
    RuntimeMissing,
    /// Custom FFmpeg Whisper: files are not set up in Transcription Settings.
    CustomNotSetUp,
}

impl SetupProblem {
    pub fn message(&self) -> &'static str {
        match self {
            Self::ModelMissing => tr!("This model isn't downloaded yet."),
            Self::RuntimeMissing => {
                tr!("Photo Agent's FFmpeg Whisper runtime wasn't found. Pick Custom FFmpeg Whisper and set it up in Transcription Settings, or pick another provider.")
            }
            Self::CustomNotSetUp => {
                tr!("Set up the custom FFmpeg Whisper files and consent in Transcription Settings, or pick another provider.")
            }
        }
    }
}

/// The FFmpeg backend for a Whisper provider, or why it is not ready. Blocking (file probes);
/// call off the UI thread.
pub fn ffmpeg_backend(settings: &DictationSettings) -> std::result::Result<FfmpegWhisperBackend, SetupProblem> {
    match settings.provider() {
        ProviderChoice::Whisper => {
            let model = installed_whisper_model(settings.whisper_model()).ok_or(SetupProblem::ModelMissing)?;
            let runtime = managed_whisper_runtime().ok_or(SetupProblem::RuntimeMissing)?;
            Ok(FfmpegWhisperBackend {
                ffmpeg: runtime.ffmpeg,
                model,
                vad_model: runtime.vad_model.filter(|_| settings.use_vad),
                language: settings.whisper_language.clone(),
                use_gpu: settings.use_gpu,
                translate: settings.translate,
            })
        }
        ProviderChoice::CustomWhisper | ProviderChoice::AppleSpeech => {
            let custom = crate::voice_memo::load_transcription_settings();
            let model = PathBuf::from(custom.whisper_model_path.trim());
            let ffmpeg = custom.ffmpeg_path.trim();
            if ffmpeg.is_empty() || !model.is_file() {
                return Err(SetupProblem::CustomNotSetUp);
            }
            let probe = crate::voice_memo::probe_ffmpeg_whisper(&custom);
            if !probe.has_whisper_filter {
                return Err(SetupProblem::CustomNotSetUp);
            }
            let vad = PathBuf::from(custom.silero_vad_model_path.trim());
            Ok(FfmpegWhisperBackend {
                ffmpeg: PathBuf::from(ffmpeg),
                model,
                vad_model: (settings.use_vad && custom.enable_silero_vad && vad.is_file()).then_some(vad),
                language: settings.whisper_language.clone(),
                use_gpu: settings.use_gpu,
                translate: settings.translate,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UTF-16 offset → character offset, for porting SwiftUI's `NSRange` tests.
    fn chars_at_utf16(text: &str, utf16: usize) -> usize {
        let mut units = 0;
        for (i, c) in text.chars().enumerate() {
            if units >= utf16 {
                return i;
            }
            units += c.len_utf16();
        }
        text.chars().count()
    }

    fn insert_at(dictated: &str, text: &str, location: usize, length: usize) -> String {
        let start = chars_at_utf16(text, location);
        let end = chars_at_utf16(text, location + length);
        insert(dictated, text, start..end).map_or_else(|| text.to_string(), |e| e.text)
    }

    // SwiftUI CaptionWorkspaceSpeedToolsTests: dictationInsertion* tests.
    #[test]
    fn dictation_appends_with_a_space_after_existing_text() {
        assert_eq!(
            insert_at(" Mål i siste minutt. ", "Norge slo Danmark.", 18, 0),
            "Norge slo Danmark. Mål i siste minutt."
        );
        assert_eq!(insert_at("Mål.", "", 0, 0), "Mål.");
        assert_eq!(insert_at("Mål.", "Linje\n", 6, 0), "Linje\nMål.");
    }

    #[test]
    fn dictation_spaces_into_the_middle_of_a_sentence() {
        assert_eq!(insert_at("knepent", "Norge slo Danmark", 9, 0), "Norge slo knepent Danmark");
        assert_eq!(insert_at("knepent", "Norge slo Danmark", 10, 0), "Norge slo knepent Danmark");
    }

    #[test]
    fn dictation_keeps_punctuation_attached_and_replaces_selections() {
        assert_eq!(insert_at("i Bergen", "Norge vant.", 10, 0), "Norge vant i Bergen.");
        assert_eq!(
            insert_at("Sverige", "Norge slo Danmark i dag", 10, 7),
            "Norge slo Sverige i dag"
        );
    }

    #[test]
    fn dictation_counts_emoji_by_utf16_like_appkit() {
        assert_eq!(insert_at("jubel", "Mål 🎉", 6, 0), "Mål 🎉 jubel");
        let edit = insert("jubel", "Mål 🎉", 5..5).unwrap();
        assert_eq!(edit.caret, 11);
        assert_eq!(edit.insertion, " jubel");
    }

    #[test]
    fn empty_dictation_inserts_nothing() {
        assert_eq!(spaced("  \n", "Tekst", 0..0), "");
        assert!(insert(" ", "Tekst", 5..5).is_none());
    }

    #[test]
    fn dictation_goes_to_the_saved_caret_only_while_the_text_is_unchanged() {
        assert_eq!(insertion_selection("abc def", "abc def", Some(3..3)), 3..3);
        assert_eq!(insertion_selection("abc def!", "abc def", Some(3..3)), 8..8);
        assert_eq!(insertion_selection("abc", "abc", None), 3..3);
        assert_eq!(insertion_selection("abc", "abc", Some(9..12)), 3..3);
    }

    // SwiftUI CaptionWorkspaceSpeedToolsTests: the dictation workspace lands in the real path.
    #[cfg(unix)]
    #[test]
    fn dictation_workspace_resolves_a_symlinked_temporary_root() {
        let base = real_temp_dir().join(format!("apa-dictation-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = base.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let workspace = create_workspace(&link).unwrap();
        assert!(workspace.starts_with(real_path(&real)), "{}", workspace.display());
        assert!(!workspace.starts_with(&link));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&workspace).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        remove_workspace(&workspace);
        assert!(!workspace.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn busy_guard_allows_one_transcription_at_a_time() {
        let first = begin_transcription().expect("free");
        assert!(begin_transcription().is_none());
        drop(first);
        assert!(begin_transcription().is_some());
    }

    #[test]
    fn provider_raw_values_and_titles_match_swiftui() {
        for (choice, raw, title) in [
            (ProviderChoice::AppleSpeech, "appleSpeech", "Apple Speech"),
            (ProviderChoice::Whisper, "whisper", "Whisper"),
            (ProviderChoice::CustomWhisper, "customWhisper", "Custom FFmpeg Whisper"),
        ] {
            assert_eq!(choice.raw_value(), raw);
            assert_eq!(ProviderChoice::from_raw_value(raw), Some(choice));
            assert_eq!(choice.title(), title);
        }
        assert_eq!(ProviderChoice::from_raw_value("siri"), None);
    }

    #[test]
    fn settings_read_swiftui_keys_and_defaults() {
        let path = std::env::temp_dir().join(format!("apa-dictation-defaults-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let defaults = SwiftDefaults::json_file(&path);

        let fresh = DictationSettings::from_defaults(&defaults, "nb_NO");
        assert_eq!(fresh.stored_provider, ProviderChoice::AppleSpeech);
        assert_eq!(fresh.apple_locale, "nb_NO");
        assert_eq!(fresh.whisper_language, "auto");
        assert_eq!(fresh.whisper_model_id, "base");
        assert!(fresh.use_gpu && fresh.use_vad && !fresh.translate);

        defaults.set_string(PROVIDER_KEY, "whisper").unwrap();
        defaults.set_string(APPLE_SPEECH_LOCALE_KEY, " en_GB ").unwrap();
        defaults.set_string(WHISPER_LANGUAGE_KEY, "no").unwrap();
        defaults.set_string(WHISPER_MODEL_KEY, "nb-small").unwrap();
        defaults.set_bool(WHISPER_USE_GPU_KEY, false).unwrap();
        let stored = DictationSettings::from_defaults(&defaults, "nb_NO");
        assert_eq!(stored.provider(), ProviderChoice::Whisper);
        assert_eq!(stored.apple_locale, "en_GB");
        assert_eq!(stored.whisper_language, "no");
        assert_eq!(stored.whisper_model().title, "Norwegian Small (NbAiLab)");
        assert!(!stored.use_gpu);

        defaults.set_string(WHISPER_LANGUAGE_KEY, "Norsk!").unwrap();
        defaults.set_string(WHISPER_MODEL_KEY, "huge").unwrap();
        let invalid = DictationSettings::from_defaults(&defaults, "nb_NO");
        assert_eq!(invalid.whisper_language, "auto");
        assert_eq!(invalid.whisper_model_id, "base");

        DictationSettings::save_whisper_language(&defaults, " NN ").unwrap();
        assert_eq!(defaults.string(WHISPER_LANGUAGE_KEY).as_deref(), Some("nn"));
        DictationSettings::save_provider(&defaults, ProviderChoice::CustomWhisper).unwrap();
        assert_eq!(defaults.string(PROVIDER_KEY).as_deref(), Some("customWhisper"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn whisper_languages_list_norwegian_first_then_by_title() {
        let languages = whisper_languages();
        assert_eq!(languages[0], ("auto", "Detect Automatically"));
        assert_eq!(languages[1], ("no", "Norwegian"));
        assert_eq!(languages[2], ("nn", "Norwegian Nynorsk"));
        assert_eq!(languages[3], ("af", "Afrikaans"));
        assert_eq!(languages.len(), 101); // Detect Automatically + 100 languages
        assert_eq!(whisper_language_title("haw"), "Hawaiian");
        assert_eq!(whisper_language_title("xx"), "xx");
        assert!(is_valid_whisper_language("yue") && !is_valid_whisper_language("nob"));
    }

    #[test]
    fn locale_resolution_prefers_exact_then_region_then_language() {
        let supported: Vec<String> =
            ["en_US", "en_GB", "nb_NO", "sv_SE"].iter().map(|s| s.to_string()).collect();
        assert_eq!(resolve_locale("en-GB", &supported).as_deref(), Some("en_GB"));
        assert_eq!(resolve_locale("no_NO", &supported).as_deref(), Some("nb_NO"));
        assert_eq!(resolve_locale("en_NO", &supported).as_deref(), Some("en_US"));
        assert_eq!(resolve_locale("de_DE", &supported), None);
    }

    #[test]
    fn installed_models_use_swiftui_names_and_variant_hints() {
        let dir = std::env::temp_dir().join(format!("apa-whisper-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tiny = whisper_model("tiny").unwrap();
        let nb_large = whisper_model("nb-large").unwrap();
        let large = whisper_model("large-v3").unwrap();
        assert_eq!(installed_whisper_model_in(tiny, &dir, Vec::new), None);

        let shared = vec![
            (PathBuf::from("/cache/nb-whisper-large/ggml-model.bin"), nb_large.byte_count),
            (PathBuf::from("/cache/whisper.cpp/ggml-tiny.bin"), tiny.byte_count),
        ];
        assert_eq!(
            installed_whisper_model_in(nb_large, &dir, || shared.clone()),
            Some(PathBuf::from("/cache/nb-whisper-large/ggml-model.bin"))
        );
        // Same byte count as nb-large, but the path says NbAiLab: not the standard model.
        assert_eq!(installed_whisper_model_in(large, &dir, || shared.clone()), None);
        assert_eq!(
            installed_whisper_model_in(tiny, &dir, || shared.clone()),
            Some(PathBuf::from("/cache/whisper.cpp/ggml-tiny.bin"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ffmpeg_filter_matches_swiftui_runner_options() {
        let backend = FfmpegWhisperBackend {
            ffmpeg: PathBuf::from("/opt/ffmpeg"),
            model: PathBuf::from("/m/ggml-base.bin"),
            vad_model: Some(PathBuf::from("/m/vad.bin")),
            language: "no".into(),
            use_gpu: true,
            translate: false,
        };
        let args = backend.args(Path::new("/w/dictation.wav"), Path::new("/w/out.txt"));
        let filter = &args[args.iter().position(|a| a == "-af").unwrap() + 1];
        assert_eq!(
            filter,
            "whisper=model=/m/ggml-base.bin:language=no:use_gpu=true:queue=25s\
             :vad_model=/m/vad.bin:vad_threshold=0.35:vad_min_speech_duration=0.25\
             :vad_min_silence_duration=0.5:format=text:destination=/w/out.txt"
        );
        assert_eq!(normalize_transcript(" Mål\n i  siste\nminutt.\n"), "Mål i siste minutt.");
    }
}
