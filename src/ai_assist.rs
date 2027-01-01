//! Local / remote Vision-Language Model (VLM) helpers matching SwiftUI
//! `AutoDevelopVLMAdvisor` and `DescriptionAssistantView`.
//!
//! Talks to any user-configured Ollama (`/api/chat`) or OpenAI-compatible
//! (`/v1/chat/completions`) multimodal endpoint using `curl` with strict timeouts
//! and deterministic JSON extraction + bounds clamping.

use crate::decoder::{PhotoDecoder, RawlerDecoder};
use crate::edits::EditSettings;
use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// SwiftUI `DescriptionAssistantAvailability.isAvailable` (3.0.0): the AI Description Assistant
/// (caption drafts, Improve Descriptions with AI…, its two Settings panes and the vision-model
/// Develop advice that shares its model setup) is deferred to 3.1, so its UI is hidden and the
/// configured model isn't used. Settings and code stay intact. Dictation is separate and ships.
pub const DESCRIPTION_ASSISTANT_AVAILABLE: bool = false;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VlmProviderKind {
    #[default]
    OpenAiCompatible,
    OllamaNative,
}

impl VlmProviderKind {
    pub const ALL: [Self; 2] = [Self::OpenAiCompatible, Self::OllamaNative];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "OpenAI-Compatible (Ollama /v1, LM Studio, llama.cpp)",
            Self::OllamaNative => "Ollama Native (/api/chat)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "OpenAI /v1",
            Self::OllamaNative => "Ollama Native",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DescriptionStyle {
    #[default]
    WireCaption,
    EditorialNews,
    SportsAction,
    DetailedAltText,
}

impl DescriptionStyle {
    pub const ALL: [Self; 4] = [
        Self::WireCaption,
        Self::EditorialNews,
        Self::SportsAction,
        Self::DetailedAltText,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::WireCaption => "Wire / AP Style",
            Self::EditorialNews => "Editorial News",
            Self::SportsAction => "Sports Action",
            Self::DetailedAltText => "Accessible Alt Text",
        }
    }

    pub fn guidance(self) -> &'static str {
        match self {
            Self::WireCaption => {
                "Concise AP/Reuters wire photojournalism caption: present tense for action, factual, neutral, incorporating supplied names/location/event without inventing unverified facts."
            }
            Self::EditorialNews => {
                "Clear journalistic editorial caption describing subject, expression, setting, and context strictly grounded in the image and supplied facts."
            }
            Self::SportsAction => {
                "Crisp sports wire caption highlighting athlete action, uniform/jersey cues if visible, and verified roster/person names from context."
            }
            Self::DetailedAltText => {
                "Objective, screen-reader-friendly visual description covering foreground subject, composition, lighting, and setting."
            }
        }
    }
}

/// Persisted settings for VLM Auto Draft Advisor & AI Description Assistant (`vlm_settings.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VlmSettings {
    pub enabled: bool,
    pub provider: VlmProviderKind,
    pub endpoint_url: String,
    pub model_name: String,
    pub api_key: String,
    pub timeout_secs: u64,
    pub auto_draft_advisor_enabled: bool,
    pub description_style: DescriptionStyle,
}

impl Default for VlmSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: VlmProviderKind::OpenAiCompatible,
            endpoint_url: "http://127.0.0.1:11434/v1/chat/completions".to_string(),
            model_name: "qwen2.5vl:7b".to_string(),
            api_key: String::new(),
            timeout_secs: 45,
            auto_draft_advisor_enabled: true,
            description_style: DescriptionStyle::WireCaption,
        }
    }
}

pub fn vlm_settings_path() -> PathBuf {
    app_config_dir().join("vlm_settings.json")
}

pub fn load_vlm_settings() -> VlmSettings {
    std::fs::read_to_string(vlm_settings_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_vlm_settings(settings: &VlmSettings) -> Result<()> {
    let path = vlm_settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = path.with_extension(format!("json.tmp.{}.{nanos}", std::process::id()));
    write_private_file(&tmp, json.as_bytes())?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

fn write_private_file(path: &Path, data: &[u8]) -> Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(data)?;
    Ok(())
}

/// Structured exposure/color/tone recommendation returned by `AutoDevelopVLMAdvisor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoDevelopVlmAdvice {
    pub exposure_delta: f32,
    pub temperature_delta: f32,
    pub tint_delta: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub vibrance: f32,
    pub confidence: f32,
    pub rationale: String,
}

impl Default for AutoDevelopVlmAdvice {
    fn default() -> Self {
        Self {
            exposure_delta: 0.0,
            temperature_delta: 0.0,
            tint_delta: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            vibrance: 0.0,
            confidence: 0.5,
            rationale: String::new(),
        }
    }
}

impl AutoDevelopVlmAdvice {
    pub fn clamp_safe(mut self) -> Self {
        self.exposure_delta = self.exposure_delta.clamp(-2.5, 2.5);
        self.temperature_delta = self.temperature_delta.clamp(-0.6, 0.6);
        self.tint_delta = self.tint_delta.clamp(-0.5, 0.5);
        self.contrast = self.contrast.clamp(-0.6, 0.6);
        self.highlights = self.highlights.clamp(-1.0, 1.0);
        self.shadows = self.shadows.clamp(-1.0, 1.0);
        self.vibrance = self.vibrance.clamp(-0.5, 0.6);
        self.confidence = self.confidence.clamp(0.0, 1.0);
        self
    }

    pub fn apply_to_edit_settings(&self, edits: &mut EditSettings) {
        let c = self.clone().clamp_safe();
        edits.exposure = (edits.exposure + c.exposure_delta).clamp(-5.0, 5.0);
        edits.temperature = (edits.temperature + c.temperature_delta).clamp(-1.0, 1.0);
        edits.tint = (edits.tint + c.tint_delta).clamp(-1.0, 1.0);
        edits.contrast = (edits.contrast + c.contrast).clamp(-1.0, 1.0);
        edits.highlights = (edits.highlights + c.highlights).clamp(-1.0, 1.0);
        edits.shadows = (edits.shadows + c.shadows).clamp(-1.0, 1.0);
        edits.vibrance = (edits.vibrance + c.vibrance).clamp(-1.0, 1.0);
    }
}

/// Grounded metadata context sent to the local VLM Description Assistant.
#[derive(Debug, Clone, Default)]
pub struct DescriptionPromptContext {
    pub file_name: String,
    pub city: String,
    pub country: String,
    pub sublocation: String,
    pub event: String,
    pub persons_shown: Vec<String>,
    pub existing_headline: String,
    pub existing_description: String,
    pub voice_memo_transcript: Option<String>,
    pub custom_instruction: String,
    pub style: DescriptionStyle,
}

/// Structured caption/headline/keywords draft returned by `DescriptionAssistantView`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DescriptionDraftResult {
    pub headline: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub alt_text: String,
    pub rationale: String,
}

/// Pure-Rust standard Base64 encoder (RFC 4648) so we add zero extra dependencies.
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Downscale a photo (RAW or raster) to a compact JPEG payload suitable for VLM vision inference.
pub fn encode_photo_for_vlm_jpeg(path: &Path, max_edge: u32) -> Result<Vec<u8>> {
    let decoder = RawlerDecoder;
    let dyn_img = decoder
        .load_preview_dynamic(path, max_edge.clamp(256, 1280))
        .with_context(|| format!("decode preview for VLM from {}", path.display()))?;
    let rgb = dyn_img.to_rgb8();
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    enc.encode_image(&rgb)?;
    Ok(out)
}

/// Extract the first JSON object `{ ... }` from a raw model reply (handling markdown ```json fences).
pub fn extract_json_object(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    let start = trimmed
        .find('{')
        .ok_or_else(|| anyhow!(tr!("Model reply did not contain a JSON object")))?;
    let end = trimmed
        .rfind('}')
        .ok_or_else(|| anyhow!(tr!("Model reply did not contain a closing JSON brace")))?;
    if end < start {
        return Err(anyhow!(tr!("Malformed JSON braces in model reply")));
    }
    Ok(&trimmed[start..=end])
}

pub fn parse_vlm_auto_draft_json(raw: &str) -> Result<AutoDevelopVlmAdvice> {
    let slice = extract_json_object(raw)?;
    let parsed: AutoDevelopVlmAdvice =
        serde_json::from_str(slice).with_context(|| format!("parse VLM advice JSON: {slice}"))?;
    Ok(parsed.clamp_safe())
}

pub fn parse_vlm_description_json(raw: &str) -> Result<DescriptionDraftResult> {
    let slice = extract_json_object(raw)?;
    let mut parsed: DescriptionDraftResult =
        serde_json::from_str(slice).with_context(|| format!("parse VLM description JSON: {slice}"))?;
    parsed.headline = parsed.headline.trim().to_string();
    parsed.description = parsed.description.trim().to_string();
    parsed.alt_text = parsed.alt_text.trim().to_string();
    parsed.rationale = parsed.rationale.trim().to_string();
    parsed.keywords = parsed
        .keywords
        .into_iter()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();
    Ok(parsed)
}

/// Extract assistant text content from either OpenAI `/v1/chat/completions` or Ollama `/api/chat` JSON.
pub fn extract_vlm_reply_text(resp_json: &Value) -> Result<String> {
    if let Some(err) = resp_json
        .get("error")
        .and_then(|e| e.get("message").or(Some(e)))
    {
        return Err(anyhow!(tr!("VLM endpoint error: %@", err)));
    }
    // OpenAI /v1/chat/completions shape
    if let Some(content) = resp_json
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
    {
        return Ok(content.to_string());
    }
    // Ollama native /api/chat shape
    if let Some(content) = resp_json.pointer("/message/content").and_then(Value::as_str) {
        return Ok(content.to_string());
    }
    Err(anyhow!(tr!(
        "Unrecognized VLM response shape (expected choices[0].message.content or message.content)"
    )))
}

fn post_vlm_vision_prompt(
    settings: &VlmSettings,
    jpeg_bytes: &[u8],
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String> {
    let url = settings.endpoint_url.trim();
    if url.is_empty() {
        return Err(anyhow!(tr!(
            "VLM endpoint URL is empty. Configure it in Settings → Transcription."
        )));
    }
    let model = settings.model_name.trim();
    if model.is_empty() {
        return Err(anyhow!(tr!(
            "VLM model name is empty. Configure it in Settings → Transcription."
        )));
    }

    let b64 = base64_encode(jpeg_bytes);
    let body = match settings.provider {
        VlmProviderKind::OpenAiCompatible => json!({
            "model": model,
            "temperature": 0.2,
            "messages": [
                { "role": "system", "content": system_prompt },
                {
                    "role": "user",
                    "content": [
                        { "type": "text", "text": user_prompt },
                        {
                            "type": "image_url",
                            "image_url": { "url": format!("data:image/jpeg;base64,{b64}") }
                        }
                    ]
                }
            ]
        }),
        VlmProviderKind::OllamaNative => json!({
            "model": model,
            "stream": false,
            "options": { "temperature": 0.2 },
            "messages": [
                { "role": "system", "content": system_prompt },
                {
                    "role": "user",
                    "content": user_prompt,
                    "images": [b64]
                }
            ]
        }),
    };

    if !(url.starts_with("http://") || url.starts_with("https://"))
        || url.contains(['\r', '\n', '\0'])
    {
        return Err(anyhow!(tr!("VLM endpoint URL must start with http:// or https://.")));
    }

    let payload = serde_json::to_vec(&body)?;
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "--fail-with-body",
        "--globoff",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--max-time",
        &settings.timeout_secs.clamp(5, 180).to_string(),
        "-H",
        "Content-Type: application/json",
    ]);

    // Pass Authorization header via a 0600 temp curl config file instead of CLI argv
    // so the API key is never exposed in `ps` / `/proc/<pid>/cmdline`.
    let api_key = settings.api_key.trim();
    let mut auth_cfg_path: Option<PathBuf> = None;
    if !api_key.is_empty() {
        if api_key.contains(['\r', '\n', '\0']) {
            return Err(anyhow!(tr!("VLM API key contains invalid control characters.")));
        }
        let escaped = api_key.replace('\\', "\\\\").replace('"', "\\\"");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let cfg_path = std::env::temp_dir().join(format!(
            "apa_vlm_auth_{}_{nanos}.cfg",
            std::process::id()
        ));
        write_private_file(
            &cfg_path,
            format!("header = \"Authorization: Bearer {escaped}\"\n").as_bytes(),
        )?;
        cmd.arg("-K").arg(&cfg_path);
        auth_cfg_path = Some(cfg_path);
    }
    cmd.args(["--data-binary", "@-", "--", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let child_res = cmd
        .spawn()
        .context(tr!("Failed to launch curl for local/remote VLM HTTP request"));
    let mut child = match child_res {
        Ok(c) => c,
        Err(e) => {
            if let Some(p) = auth_cfg_path {
                let _ = std::fs::remove_file(p);
            }
            return Err(e);
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        // Ignore BrokenPipe so HTTP 4xx/5xx error bodies from curl aren't masked
        if let Err(e) = stdin.write_all(&payload)
            && e.kind() != std::io::ErrorKind::BrokenPipe
        {
            if let Some(p) = auth_cfg_path {
                let _ = std::fs::remove_file(p);
            }
            return Err(e.into());
        }
    }
    let output = child.wait_with_output();
    if let Some(p) = auth_cfg_path {
        let _ = std::fs::remove_file(p);
    }
    let output = output?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(anyhow!(tr!(
            "VLM request failed (%1$@): %2$@ %3$@",
            url,
            stderr.trim(),
            stdout.trim()
        )));
    }
    let resp_json: Value =
        serde_json::from_slice(&output.stdout).context(tr!("VLM endpoint returned non-JSON body"))?;
    extract_vlm_reply_text(&resp_json)
}

/// Run `AutoDevelopVLMAdvisor`: ask the configured VLM for conservative photojournalism tonal
/// and white-balance adjustments for a photo.
pub fn request_vlm_auto_draft_advice(
    settings: &VlmSettings,
    jpeg_bytes: &[u8],
    scene_hint: &str,
) -> Result<AutoDevelopVlmAdvice> {
    let sys = "You are a photojournalism color & exposure advisor. Respond ONLY with a compact JSON object with keys: exposure_delta (-2.0..2.0 EV), temperature_delta (-0.4..0.4), tint_delta (-0.3..0.3), contrast (-0.4..0.4), highlights (-0.8..0.8), shadows (-0.8..0.8), vibrance (-0.3..0.4), confidence (0.0..1.0), rationale (short string). Keep editorial realism.";
    let user = format!(
        "Analyze exposure, highlight clipping, shadow detail, and white balance cast for this photo ({scene_hint}). Return strict JSON only."
    );
    let reply = post_vlm_vision_prompt(settings, jpeg_bytes, sys, &user)?;
    parse_vlm_auto_draft_json(&reply)
}

/// Run `DescriptionAssistantView`: ask the configured VLM to draft an IPTC Headline, Description,
/// Keywords, and Alt Text grounded strictly in the visual frame + supplied editorial metadata.
pub fn request_vlm_description_draft(
    settings: &VlmSettings,
    jpeg_bytes: &[u8],
    ctx: &DescriptionPromptContext,
) -> Result<DescriptionDraftResult> {
    let sys = "You are a photojournalism IPTC caption assistant. Never invent names, dates, or locations not provided in the context. Respond ONLY with a strict JSON object containing keys: headline (string), description (string), keywords (array of lowercase strings), alt_text (string), rationale (short string).";
    let mut facts = Vec::new();
    if !ctx.event.trim().is_empty() {
        facts.push(format!("Event: {}", ctx.event.trim()));
    }
    if !ctx.sublocation.trim().is_empty() || !ctx.city.trim().is_empty() || !ctx.country.trim().is_empty() {
        facts.push(format!(
            "Location: {}, {}, {}",
            ctx.sublocation.trim(),
            ctx.city.trim(),
            ctx.country.trim()
        ));
    }
    if !ctx.persons_shown.is_empty() {
        facts.push(format!("Verified persons shown: {}", ctx.persons_shown.join(", ")));
    }
    if let Some(ref tr) = ctx.voice_memo_transcript
        && !tr.trim().is_empty()
    {
        facts.push(format!("Photographer voice memo transcript: {}", tr.trim()));
    }
    if !ctx.existing_headline.trim().is_empty() {
        facts.push(format!("Existing headline: {}", ctx.existing_headline.trim()));
    }
    if !ctx.existing_description.trim().is_empty() {
        facts.push(format!("Existing description: {}", ctx.existing_description.trim()));
    }
    if !ctx.custom_instruction.trim().is_empty() {
        facts.push(format!("Photographer instruction: {}", ctx.custom_instruction.trim()));
    }
    let user = format!(
        "Style: {} — {}\nFile: {}\nVerified facts:\n{}\nDraft strict JSON now.",
        ctx.style.label(),
        ctx.style.guidance(),
        ctx.file_name,
        if facts.is_empty() {
            "(none supplied — describe only what is visually observable)".to_string()
        } else {
            facts.join("\n")
        }
    );
    let reply = post_vlm_vision_prompt(settings, jpeg_bytes, sys, &user)?;
    parse_vlm_description_json(&reply)
}

/// Curated recommended local Description / caption models (updated in SwiftUI PR #165:
/// Inkling-2-Mini & Muse Glimmer 1.5 30B replace legacy Ministral 3 14B & Gemma 4 26B).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct RecommendedDescriptionModel {
    pub id: &'static str,
    pub title: &'static str,
    pub repo: &'static str,
    pub file_name: &'static str,
    pub recommended_ram_gb: u32,
    pub purpose: &'static str,
}

pub const RECOMMENDED_DESCRIPTION_MODELS: &[RecommendedDescriptionModel] = &[
    RecommendedDescriptionModel {
        id: "gemma-4-12b-it-q4-k-m",
        title: "Gemma 4 12B — Recommended",
        repo: "unsloth/gemma-4-12B-it-GGUF",
        file_name: "gemma-4-12b-it-Q4_K_M.gguf",
        recommended_ram_gb: 24,
        purpose: "Recommended balance of multilingual writing quality and memory use.",
    },
    RecommendedDescriptionModel {
        id: "gemma-4-e4b-it-q4-k-m",
        title: "Gemma 4 E4B — Lightweight",
        repo: "unsloth/gemma-4-E4B-it-GGUF",
        file_name: "gemma-4-E4B-it-Q4_K_M.gguf",
        recommended_ram_gb: 16,
        purpose: "Lighter Gemma 4 option for machines with less memory.",
    },
    RecommendedDescriptionModel {
        id: "qwen-3-5-9b-q4-k-m",
        title: "Qwen3.5 9B",
        repo: "unsloth/Qwen3.5-9B-GGUF",
        file_name: "Qwen3.5-9B-Q4_K_M.gguf",
        recommended_ram_gb: 16,
        purpose: "Smaller multilingual alternative for grammar and wording assistance.",
    },
    RecommendedDescriptionModel {
        id: "inkling-2-mini-ud-q4-k-m",
        title: "Inkling-2-Mini — Fast MoE",
        repo: "unsloth/Inkling-2-Mini-GGUF",
        file_name: "Inkling-2-Mini-UD-Q4_K_M.gguf",
        recommended_ram_gb: 32,
        purpose: "Fast 26.4B mixture-of-experts model (3.4B active params/token). Needs 32 GB RAM.",
    },
    RecommendedDescriptionModel {
        id: "muse-glimmer-1-5-30b-ud-q4-k-xl",
        title: "Muse Glimmer 1.5 30B — High quality",
        repo: "unsloth/Muse-Glimmer-1.5-30B-GGUF",
        file_name: "Muse-Glimmer-1.5-30B-UD-Q4_K_XL.gguf",
        recommended_ram_gb: 32,
        purpose: "High-quality 30B dense model for polished writing and reasoning.",
    },
];

/// Local GGUF or MLX description model discovered read-only in shared caches (PR #165).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredDescriptionModel {
    pub path: PathBuf,
    pub name: String,
    pub source: String,
    pub format: String,
}

impl DiscoveredDescriptionModel {
    pub fn display_title(&self) -> String {
        format!("{} · {} · {}", self.name, self.format, self.source)
    }
}

pub fn is_gguf_file(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    use std::io::Read;
    f.read_exact(&mut magic).is_ok() && &magic == b"GGUF"
}

pub fn is_mlx_model_dir(dir: &Path) -> bool {
    let cfg = dir.join("config.json");
    let tok_cfg = dir.join("tokenizer_config.json");
    if !cfg.is_file() || !tok_cfg.is_file() {
        return false;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut has_safetensors = false;
    let mut has_tokenizer = false;
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("safetensors"))
        {
            has_safetensors = true;
        }
        if let Some(n) = p.file_name().and_then(|s| s.to_str())
            && matches!(n, "tokenizer.json" | "tokenizer.model")
        {
            has_tokenizer = true;
        }
    }
    has_safetensors && has_tokenizer
}

pub fn shared_description_model_locations(home: &Path) -> Vec<(PathBuf, &'static str, bool)> {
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
    let llama_cache = std::env::var_os("LLAMA_CACHE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("Library/Caches/llama.cpp"));
    let ollama_models = std::env::var_os("OLLAMA_MODELS")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".ollama/models"));
    let app_support = home.join("Library/Application Support");
    vec![
        // Models downloaded by Photo Agent (SwiftUI)'s Description Assistant (D8).
        (
            crate::app_paths::swift_app_support_dir().join("DescriptionModels"),
            "Photo Agent (SwiftUI)",
            false,
        ),
        (hf_hub, "Hugging Face", false),
        (home.join(".cache/huggingface/hub"), "Hugging Face", false),
        (llama_cache, "llama.cpp", false),
        (cache.join("llama.cpp"), "llama.cpp", false),
        (ollama_models, "Ollama", true),
        (
            app_support.join("me.aagedal.AgentSuperviser/models"),
            "Aagedal Agent Superviser",
            false,
        ),
        (
            app_support.join("me.aagedal.AgentSuperviser/judge"),
            "Aagedal Agent Superviser",
            false,
        ),
        (
            app_support.join("AagedalMediaConverter/models"),
            "Aagedal Media Converter",
            false,
        ),
        (app_support.join("com.pais.handy/models"), "Handy", false),
        (home.join(".unsloth/studio/models"), "Unsloth Studio", false),
        (cache.join("unsloth"), "Unsloth Studio", false),
        (home.join(".lmstudio/models"), "LM Studio", false),
    ]
}

/// Read-only scan of shared local AI model caches (Photo Agent (SwiftUI), Hugging Face, llama.cpp, Ollama,
/// Aagedal Agent Superviser, Aagedal Media Converter, Handy, Unsloth Studio, LM Studio).
pub fn discover_shared_description_models() -> Vec<DiscoveredDescriptionModel> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    discover_shared_description_models_in(&shared_description_model_locations(&home))
}

pub fn discover_shared_description_models_in(
    locations: &[(PathBuf, &str, bool)],
) -> Vec<DiscoveredDescriptionModel> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut seen_roots = std::collections::HashSet::new();

    for (base, source, is_ollama) in locations {
        let root = if *is_ollama {
            base.join("manifests")
        } else {
            base.clone()
        };
        if !root.is_dir() {
            continue;
        }
        let norm_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        if !seen_roots.insert(norm_root) {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        let mut visited = 0usize;
        while let Some((dir, depth)) = stack.pop() {
            if depth > 8 || visited > 10_000 {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                visited += 1;
                if visited > 10_000 {
                    break;
                }
                let p = entry.path();
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if fname.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    if matches!(fname, "blobs" | "refs" | ".git") {
                        continue;
                    }
                    if !*is_ollama && is_mlx_model_dir(&p) {
                        let phys = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                        if seen.insert(phys.clone()) {
                            let display_name = p
                                .components()
                                .filter_map(|c| c.as_os_str().to_str())
                                .find(|s| s.starts_with("models--"))
                                .map(|s| s[8..].replace("--", "/"))
                                .unwrap_or_else(|| fname.to_string());
                            found.push(DiscoveredDescriptionModel {
                                path: phys,
                                name: display_name,
                                source: (*source).to_string(),
                                format: "MLX".to_string(),
                            });
                        }
                        continue;
                    }
                    stack.push((p, depth + 1));
                    continue;
                }
                if *is_ollama {
                    if let Ok(txt) = std::fs::read_to_string(&p)
                        && let Ok(val) = serde_json::from_str::<Value>(&txt)
                        && let Some(layers) = val.get("layers").and_then(|v| v.as_array())
                    {
                        let has_adapter = layers.iter().any(|l| {
                            l.get("mediaType").and_then(|m| m.as_str())
                                == Some("application/vnd.ollama.image.adapter")
                        });
                        if has_adapter {
                            continue;
                        }
                        let model_layers: Vec<&Value> = layers
                            .iter()
                            .filter(|l| {
                                l.get("mediaType").and_then(|m| m.as_str())
                                    == Some("application/vnd.ollama.image.model")
                            })
                            .collect();
                        if model_layers.len() == 1
                            && let Some(digest) =
                                model_layers[0].get("digest").and_then(|d| d.as_str())
                            && digest.starts_with("sha256:")
                            && digest.len() == 71
                            && digest[7..].chars().all(|c| c.is_ascii_hexdigit())
                        {
                            let blob = base.join("blobs").join(digest.replace(':', "-"));
                            if is_gguf_file(&blob) {
                                let phys =
                                    std::fs::canonicalize(&blob).unwrap_or_else(|_| blob.clone());
                                if seen.insert(phys.clone()) {
                                    let parent_name = p
                                        .parent()
                                        .and_then(|pp| pp.file_name())
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("model");
                                    found.push(DiscoveredDescriptionModel {
                                        path: phys,
                                        name: format!("{parent_name}:{fname}"),
                                        source: (*source).to_string(),
                                        format: "GGUF".to_string(),
                                    });
                                }
                            }
                        }
                    }
                } else if p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
                    && !fname.contains("-of-")
                    && is_gguf_file(&p)
                {
                    let phys = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                    if seen.insert(phys.clone()) {
                        let stem = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(fname)
                            .to_string();
                        found.push(DiscoveredDescriptionModel {
                            path: phys,
                            name: stem,
                            source: (*source).to_string(),
                            format: "GGUF".to_string(),
                        });
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| {
        a.display_title()
            .to_ascii_lowercase()
            .cmp(&b.display_title().to_ascii_lowercase())
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_and_vlm_json_parsers_handle_fenced_replies_and_clamping() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");

        let raw_advice = "```json\n{\"exposure_delta\": 9.5, \"temperature_delta\": -0.15, \"highlights\": -0.4, \"shadows\": 0.35, \"confidence\": 0.91, \"rationale\": \"Slightly underexposed backlight\"}\n```";
        let advice = parse_vlm_auto_draft_json(raw_advice).unwrap();
        assert!((advice.exposure_delta - 2.5).abs() < 1e-4, "must clamp extreme EV");
        assert!((advice.temperature_delta + 0.15).abs() < 1e-4);

        let mut edits = EditSettings::default();
        advice.apply_to_edit_settings(&mut edits);
        assert!((edits.exposure - 2.5).abs() < 1e-4);
        assert!((edits.shadows - 0.35).abs() < 1e-4);

        let raw_desc = "Here is the draft:\n{\"headline\":\"Press Conference in Oslo\",\"description\":\"Officials answer questions during the briefing.\",\"keywords\":[\"oslo\",\"politics\",\"\"],\"alt_text\":\"Two speakers at podiums\"}";
        let desc = parse_vlm_description_json(raw_desc).unwrap();
        assert_eq!(desc.headline, "Press Conference in Oslo");
        assert_eq!(desc.keywords, vec!["oslo", "politics"]);

        let openai_resp = json!({ "choices": [{ "message": { "content": "ok-openai" } }] });
        assert_eq!(extract_vlm_reply_text(&openai_resp).unwrap(), "ok-openai");
        let ollama_resp = json!({ "message": { "content": "ok-ollama" } });
        assert_eq!(extract_vlm_reply_text(&ollama_resp).unwrap(), "ok-ollama");
    }

    #[test]
    fn recommended_and_shared_description_model_discovery_works() {
        // Modern catalog includes Inkling-2-Mini and Muse Glimmer 1.5 30B (PR #165)
        assert!(RECOMMENDED_DESCRIPTION_MODELS
            .iter()
            .any(|m| m.repo == "unsloth/Inkling-2-Mini-GGUF"));
        assert!(RECOMMENDED_DESCRIPTION_MODELS
            .iter()
            .any(|m| m.repo == "unsloth/Muse-Glimmer-1.5-30B-GGUF"));

        let tmp = std::env::temp_dir().join("apa_desc_discovery_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // Valid GGUF, fake GGUF, split shard GGUF, and MLX dir
        std::fs::write(tmp.join("Inkling-2-Mini.gguf"), b"GGUF\x03\x00\x00\x00").unwrap();
        std::fs::write(tmp.join("corrupt.gguf"), b"NOTG\x00\x00").unwrap();
        std::fs::write(tmp.join("model-00001-of-00002.gguf"), b"GGUF\x03\x00\x00\x00").unwrap();
        let mlx = tmp.join("models--mlx-community--gemma-4");
        std::fs::create_dir_all(&mlx).unwrap();
        std::fs::write(mlx.join("config.json"), b"{\"model_type\":\"gemma\"}").unwrap();
        std::fs::write(mlx.join("tokenizer_config.json"), b"{}").unwrap();
        std::fs::write(mlx.join("tokenizer.json"), b"{}").unwrap();
        std::fs::write(mlx.join("model.safetensors"), b"weights").unwrap();

        let discovered = discover_shared_description_models_in(&[(tmp.clone(), "Unsloth Studio", false)]);
        assert_eq!(discovered.len(), 2);
        assert!(discovered.iter().any(|m| m.name == "Inkling-2-Mini" && m.format == "GGUF"));
        assert!(discovered.iter().any(|m| m.name == "mlx-community/gemma-4" && m.format == "MLX"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
