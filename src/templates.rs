use crate::metadata::{
    ColorLabel, CreatorContactInfo, DigitalSourceType, LocationInfo, PhotoMetadata, TechnicalMeta,
};
use crate::variable_provenance::{
    MetadataVariableProvenance, VariableAffixRule, VariableListSeparatorSettings,
    VariableSpanResolutionContext, VariableSpanResolver,
};
use chrono::{Local, NaiveDate, NaiveDateTime};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Quick-reference entry for the `{}` Variable Picker UI.
#[derive(Debug, Clone, Copy)]
pub struct VariableDoc {
    pub token: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub example: &'static str,
}

impl VariableDoc {
    /// The label in the UI language (`label` stays English; it is the catalog key).
    pub fn localized_label(&self) -> &'static str {
        crate::l10n::tr(self.label)
    }

    /// The category in the UI language.
    pub fn localized_category(&self) -> &'static str {
        crate::l10n::tr(self.category)
    }
}

pub const VARIABLE_CATALOG: &[VariableDoc] = &[
    VariableDoc {
        token: "{dateCaptured:YYYY-MM-DD}",
        label: "Capture Date (ISO)",
        category: "Date",
        example: "2026-06-19",
    },
    VariableDoc {
        token: "{dateCaptured:DD.MM.YYYY}",
        label: "Capture Date (EU)",
        category: "Date",
        example: "19.06.2026",
    },
    VariableDoc {
        token: "{dateCreated:YYYYMMDD}",
        label: "Date Created (Compact)",
        category: "Date",
        example: "20260619",
    },
    VariableDoc {
        token: "{dateCreated:DDMMYYYY}",
        label: "Date Created (DDMMYYYY)",
        category: "Date",
        example: "19062026",
    },
    VariableDoc {
        token: "{timeCaptured:HH:mm:ss}",
        label: "Capture Time",
        category: "Date",
        example: "14:25:00",
    },
    VariableDoc {
        token: "{date:YYYY-MM-DD}",
        label: "Today's Date",
        category: "Date",
        example: "2026-12-13",
    },
    VariableDoc {
        token: "{year}",
        label: "Capture Year",
        category: "Date",
        example: "2026",
    },
    VariableDoc {
        token: "{persons}",
        label: "Persons Shown (L→R)",
        category: "People",
        example: "Anna Berg, Jonathan Holm",
    },
    VariableDoc {
        token: "{persons:title}",
        label: "Person Titles Only",
        category: "People",
        example: "statsminister, innsatsleder",
    },
    VariableDoc {
        token: "{persons:titleFirst}",
        label: "Persons (Title First)",
        category: "People",
        example: "statsminister Jonas Gahr Støre",
    },
    VariableDoc {
        token: "{persons:titleAfter}",
        label: "Persons (Title After)",
        category: "People",
        example: "Jonas Gahr Støre, statsminister; Jørgen Oksvold, innsatsleder",
    },
    VariableDoc {
        token: "{personsLeftToRight}",
        label: "Persons (from left)",
        category: "People",
        example: "From left: Anna Berg and Jonathan Holm",
    },
    VariableDoc {
        token: "{initials}",
        label: "Photographer Initials",
        category: "IPTC",
        example: "TA",
    },
    VariableDoc {
        token: "{city}",
        label: "City",
        category: "Location",
        example: "Oslo",
    },
    VariableDoc {
        token: "{country}",
        label: "Country",
        category: "Location",
        example: "Norway",
    },
    VariableDoc {
        token: "{sublocation}",
        label: "Sublocation / Venue",
        category: "Location",
        example: "Stortinget",
    },
    VariableDoc {
        token: "{filename}",
        label: "File Name",
        category: "File",
        example: "EED_7735.CR3",
    },
    VariableDoc {
        token: "{filenameNoExt}",
        label: "File Stem",
        category: "File",
        example: "EED_7735",
    },
    VariableDoc {
        token: "{folder}",
        label: "Folder Name",
        category: "File",
        example: "TestImages",
    },
    VariableDoc {
        token: "{camera}",
        label: "Camera Model",
        category: "Camera",
        example: "Canon EOS R1",
    },
    VariableDoc {
        token: "{lens}",
        label: "Lens",
        category: "Camera",
        example: "RF24-70mm F2.8 L IS USM",
    },
    VariableDoc {
        token: "{focalLength}",
        label: "Focal Length",
        category: "Camera",
        example: "46 mm",
    },
    VariableDoc {
        token: "{aperture}",
        label: "Aperture",
        category: "Camera",
        example: "f/5",
    },
    VariableDoc {
        token: "{shutter}",
        label: "Shutter Speed",
        category: "Camera",
        example: "1/125 s",
    },
    VariableDoc {
        token: "{iso}",
        label: "ISO",
        category: "Camera",
        example: "400",
    },
    VariableDoc {
        token: "{dimensions}",
        label: "Pixel Dimensions",
        category: "Camera",
        example: "6000x4000",
    },
    VariableDoc {
        token: "{seq:3}",
        label: "Sequence Number",
        category: "Batch",
        example: "001",
    },
    VariableDoc {
        token: "{creator}",
        label: "Creator",
        category: "IPTC",
        example: "Truls Aagedal",
    },
    VariableDoc {
        token: "{copyright}",
        label: "Copyright",
        category: "IPTC",
        example: "Truls Aagedal / TV 2",
    },
    VariableDoc {
        token: "{credit}",
        label: "Credit Line",
        category: "IPTC",
        example: "TV 2",
    },
    VariableDoc {
        token: "{event}",
        label: "Event Name",
        category: "IPTC",
        example: "Press Assignment",
    },
    VariableDoc {
        token: "{rating}",
        label: "Star Rating",
        category: "Rating",
        example: "4",
    },
    VariableDoc {
        token: "{label}",
        label: "Color Label",
        category: "Rating",
        example: "Green",
    },
    VariableDoc {
        token: "{voiceMemoTranscript}",
        label: "Voice Memo Transcript",
        category: "Audio",
        example: "Spoken field note",
    },
    // Sports: from the folder's match setup (Faces › Match Setup), SwiftUI PR #189.
    VariableDoc {
        token: "(number)",
        label: "Number",
        category: "Sports",
        example: "9",
    },
    VariableDoc {
        token: "{match}",
        label: "Match",
        category: "Sports",
        example: "Norge – Montenegro",
    },
    VariableDoc {
        token: "{team1}",
        label: "Team 1",
        category: "Sports",
        example: "Norge",
    },
    VariableDoc {
        token: "{team2}",
        label: "Team 2",
        category: "Sports",
        example: "Montenegro",
    },
    VariableDoc {
        token: "{teamCategory}",
        label: "Team category",
        category: "Sports",
        example: "women",
    },
    VariableDoc {
        token: "{teamCategory:nb}",
        label: "Team category (Norwegian)",
        category: "Sports",
        example: "kvinner",
    },
];

pub const VOICE_MEMO_TRANSCRIPT_TOKEN: &str = "{voiceMemoTranscript}";

/// Reviewed voice-memo transcript authority loaded from a photo's companion sidecar
/// (`.photo_metadata/<filename>.metadata.json` or `.photo_metadata/<stem>.transcript.txt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceMemoTranscriptContext {
    pub reviewed_text: String,
    pub source_memo_filename: Option<String>,
    pub memo_byte_count: Option<u64>,
    pub memo_sha256: Option<String>,
    pub association_profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceMemoTranscriptError {
    Missing,
    Empty,
    SourceChanged,
    IncompatibleDestinations(Vec<MetadataFieldId>),
}

impl std::fmt::Display for VoiceMemoTranscriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(
                f,
                "This photo has no voice-memo transcript."
            ),
            Self::Empty => write!(
                f,
                "This photo's voice-memo transcript is empty."
            ),
            Self::SourceChanged => write!(
                f,
                "The voice memo changed since it was linked. No transcript text was applied."
            ),
            Self::IncompatibleDestinations(fields) => {
                let names: Vec<&str> = fields.iter().map(|fld| fld.display_name()).collect();
                write!(
                    f,
                    "The voice-memo transcript cannot be inserted into: {}. Choose Headline, Description, or Instructions.",
                    names.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for VoiceMemoTranscriptError {}

/// Destination validation policy for `{voiceMemoTranscript}` (matching SwiftUI
/// `VoiceMemoTranscriptVariablePolicy`): allows editorial prose fields only and rejects
/// typed, repeatable, identifier, or controlled-vocabulary fields.
pub struct VoiceMemoTranscriptPolicy;

impl VoiceMemoTranscriptPolicy {
    pub fn is_compatible_field(field: MetadataFieldId) -> bool {
        matches!(
            field,
            MetadataFieldId::Headline | MetadataFieldId::Description | MetadataFieldId::Instructions
        )
    }

    pub fn destination_fields(meta: &PhotoMetadata) -> Vec<MetadataFieldId> {
        let mut fields = Vec::new();
        let has_token = |s: &str| s.contains(VOICE_MEMO_TRANSCRIPT_TOKEN);
        if has_token(&meta.headline) {
            fields.push(MetadataFieldId::Headline);
        }
        if has_token(&meta.description) {
            fields.push(MetadataFieldId::Description);
        }
        if meta.keywords.iter().any(|k| has_token(k)) {
            fields.push(MetadataFieldId::Keywords);
        }
        if meta.person_shown.iter().any(|p| has_token(p)) {
            fields.push(MetadataFieldId::PersonShown);
        }
        if meta.creators.iter().any(|c| has_token(c)) || has_token(&meta.creator_job_title) || has_token(&meta.caption_writer) {
            fields.push(MetadataFieldId::Creator);
        }
        if has_token(&meta.copyright) || has_token(&meta.rights_usage_terms) {
            fields.push(MetadataFieldId::Copyright);
        }
        if has_token(&meta.credit) {
            fields.push(MetadataFieldId::Credit);
        }
        if has_token(&meta.source) {
            fields.push(MetadataFieldId::Source);
        }
        if has_token(&meta.location_created.city)
            || has_token(&meta.location_shown.city)
            || has_token(&meta.contact.city)
        {
            fields.push(MetadataFieldId::City);
        }
        if has_token(&meta.location_created.country)
            || has_token(&meta.location_created.country_code)
            || has_token(&meta.location_shown.country)
            || has_token(&meta.location_shown.country_code)
            || has_token(&meta.contact.country)
        {
            fields.push(MetadataFieldId::Country);
        }
        if has_token(&meta.location_created.sublocation)
            || has_token(&meta.location_shown.sublocation)
            || has_token(&meta.location_created.state)
            || has_token(&meta.location_shown.state)
        {
            fields.push(MetadataFieldId::Sublocation);
        }
        if has_token(&meta.event) {
            fields.push(MetadataFieldId::Event);
        }
        if has_token(&meta.instructions) {
            fields.push(MetadataFieldId::Instructions);
        }
        if has_token(&meta.job_id)
            || has_token(&meta.contact.email)
            || has_token(&meta.contact.phone)
            || has_token(&meta.contact.website)
        {
            fields.push(MetadataFieldId::JobId);
        }
        fields
    }

    pub fn requires_voice_memo_transcript(meta: &PhotoMetadata) -> bool {
        !Self::destination_fields(meta).is_empty()
    }

    pub fn validate_destinations(
        meta: &PhotoMetadata,
    ) -> Result<Vec<MetadataFieldId>, VoiceMemoTranscriptError> {
        let destinations = Self::destination_fields(meta);
        let incompatible: Vec<MetadataFieldId> = destinations
            .iter()
            .copied()
            .filter(|f| !Self::is_compatible_field(*f))
            .collect();
        if !incompatible.is_empty() {
            return Err(VoiceMemoTranscriptError::IncompatibleDestinations(
                incompatible,
            ));
        }
        Ok(destinations)
    }
}

#[derive(Deserialize)]
struct SwiftSidecarTranscriptEnvelope {
    #[serde(rename = "voiceMemoTranscript")]
    voice_memo_transcript: Option<SwiftSidecarTranscriptRecord>,
}

#[derive(Deserialize)]
struct SwiftSidecarTranscriptRecord {
    #[serde(rename = "sourceMemoFilename")]
    source_memo_filename: Option<String>,
    #[serde(rename = "memoByteCount")]
    memo_byte_count: Option<u64>,
    #[serde(rename = "memoSHA256")]
    memo_sha256: Option<String>,
    #[serde(rename = "associationProfileIdentifier")]
    association_profile_identifier: Option<String>,
    #[serde(rename = "reviewedText")]
    reviewed_text: Option<String>,
}

/// Checks a transcript record against its linked audio memo (byte count and SHA-256, when
/// recorded) and returns the trimmed reviewed text, like SwiftUI's `readyVariableContext`.
fn verified_transcript_context(
    folder: &Path,
    rec: SwiftSidecarTranscriptRecord,
) -> Result<VoiceMemoTranscriptContext, VoiceMemoTranscriptError> {
    if let Some(ref memo_name) = rec.source_memo_filename {
        let memo_path = folder.join(memo_name);
        if let Ok(fs_meta) = std::fs::metadata(&memo_path) {
            if let Some(expected_len) = rec.memo_byte_count
                && fs_meta.len() != expected_len
            {
                return Err(VoiceMemoTranscriptError::SourceChanged);
            }
            if let Some(ref expected_sha) = rec.memo_sha256
                && !expected_sha.trim().is_empty()
            {
                let Ok(actual_digest) = crate::ingest::sha256_file(&memo_path) else {
                    return Err(VoiceMemoTranscriptError::SourceChanged);
                };
                let actual_hex = crate::ingest::sha256_hex(&actual_digest);
                if !actual_hex.eq_ignore_ascii_case(expected_sha.trim()) {
                    return Err(VoiceMemoTranscriptError::SourceChanged);
                }
            }
        } else if rec.memo_byte_count.is_some() || rec.memo_sha256.is_some() {
            return Err(VoiceMemoTranscriptError::SourceChanged);
        }
    }
    let text = rec.reviewed_text.unwrap_or_default();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(VoiceMemoTranscriptError::Empty);
    }
    Ok(VoiceMemoTranscriptContext {
        reviewed_text: trimmed.to_string(),
        source_memo_filename: rec.source_memo_filename,
        memo_byte_count: rec.memo_byte_count,
        memo_sha256: rec.memo_sha256,
        association_profile: rec.association_profile_identifier,
    })
}

/// Loads a photo's reviewed voice-memo transcript and verifies the linked audio memo
/// (byte count and SHA-256) when recorded. Sources, in order:
/// - SwiftUI's `voiceMemoTranscript` in `<folder>/.photo_metadata/<filename>.meta.json`;
/// - the `<filename>.metadata.json` name older Rust builds read;
/// - a plain `<stem>.transcript.txt`.
pub fn load_voice_memo_transcript_for_photo(
    photo_path: &Path,
) -> Result<VoiceMemoTranscriptContext, VoiceMemoTranscriptError> {
    let Some(folder) = photo_path.parent() else {
        return Err(VoiceMemoTranscriptError::Missing);
    };
    if let Ok(Some(sidecar)) = crate::metadata_sidecar::load(photo_path)
        && let Some(rec) = sidecar.voice_memo_transcript
    {
        let non_empty = |s: String| (!s.trim().is_empty()).then_some(s);
        // SwiftUI finds the memo through its relationship record, which a rename moves along
        // with the memo; `sourceMemoFilename` keeps the name the memo had when transcribed.
        let linked_memo = crate::sidecar_ownership::voice_memo_link(photo_path)
            .ok()
            .flatten()
            .and_then(|(_, memo)| memo.file_name().and_then(|n| n.to_str()).map(str::to_string));
        let rec = SwiftSidecarTranscriptRecord {
            source_memo_filename: linked_memo.or_else(|| non_empty(rec.source_memo_filename)),
            memo_byte_count: u64::try_from(rec.memo_byte_count).ok().filter(|n| *n > 0),
            memo_sha256: non_empty(rec.memo_sha256),
            association_profile_identifier: non_empty(rec.association_profile_identifier),
            reviewed_text: Some(rec.reviewed_text),
        };
        return verified_transcript_context(folder, rec);
    }
    let meta_dir = folder.join(".photo_metadata");
    if let Some(fname) = photo_path.file_name().and_then(|s| s.to_str()) {
        let sidecar = meta_dir.join(format!("{fname}.metadata.json"));
        if let Ok(bytes) = std::fs::read(&sidecar)
            && let Ok(env) = serde_json::from_slice::<SwiftSidecarTranscriptEnvelope>(&bytes)
            && let Some(rec) = env.voice_memo_transcript
        {
            return verified_transcript_context(folder, rec);
        }
    }

    if let Some(stem) = photo_path.file_stem().and_then(|s| s.to_str()) {
        let txt_path = meta_dir.join(format!("{stem}.transcript.txt"));
        if let Ok(raw) = std::fs::read_to_string(&txt_path) {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(VoiceMemoTranscriptError::Empty);
            }
            return Ok(VoiceMemoTranscriptContext {
                reviewed_text: trimmed.to_string(),
                source_memo_filename: None,
                memo_byte_count: None,
                memo_sha256: None,
                association_profile: None,
            });
        }
    }

    Err(VoiceMemoTranscriptError::Missing)
}

/// Atomic batch preflight for `{voiceMemoTranscript}` expansion (matching Swift PR #146):
/// - Validates compatible destinations for every photo that contains `{voiceMemoTranscript}`.
/// - Photos with `Missing` or `Empty` transcripts resolve to `None` (so `{voiceMemoTranscript}`
///   is replaced cleanly with `""` while transcribed photos insert their text).
/// - Any `SourceChanged` or `IncompatibleDestinations` error refuses the ENTIRE batch before any write.
pub fn preflight_voice_memo_batch(
    items: &[(&Path, &PhotoMetadata)],
    loader: impl Fn(&Path) -> Result<VoiceMemoTranscriptContext, VoiceMemoTranscriptError>,
) -> Result<Vec<Option<VoiceMemoTranscriptContext>>, VoiceMemoTranscriptError> {
    let mut resolved = Vec::with_capacity(items.len());
    for (path, meta) in items {
        if VoiceMemoTranscriptPolicy::requires_voice_memo_transcript(meta) {
            let _ = VoiceMemoTranscriptPolicy::validate_destinations(meta)?;
            match loader(path) {
                Ok(ctx) => resolved.push(Some(ctx)),
                Err(VoiceMemoTranscriptError::Missing | VoiceMemoTranscriptError::Empty) => {
                    resolved.push(None);
                }
                Err(fatal) => return Err(fatal),
            }
        } else {
            resolved.push(None);
        }
    }
    Ok(resolved)
}

/// Context used to expand `{variable}` tokens for a specific photo during batch application or export.
pub struct VariableContext<'a> {
    pub photo_path: &'a Path,
    pub metadata: &'a PhotoMetadata,
    pub technical: &'a TechnicalMeta,
    pub custom_vars: &'a BTreeMap<String, String>,
    pub sequence_index: usize,
}

/// Optional settings passed to variable expansion (person titles, custom list separators,
/// configured user initials, and voice memo transcript).
#[derive(Debug, Clone, Copy, Default)]
pub struct VariableResolutionOptions<'a> {
    pub voice_memo_transcript: Option<&'a str>,
    pub replace_missing_voice_memo_with_empty: bool,
    pub person_titles: Option<&'a HashMap<String, String>>,
    pub list_separators: Option<&'a VariableListSeparatorSettings>,
    pub user_initials: Option<&'a str>,
}

/// Resolve all `{variable}`, `{variable:format}`, and `{variable|fallback}` tokens in `input`.
/// By default, `{voiceMemoTranscript}` remains unresolved unless a transcript context or
/// `replace_missing_voice_memo_with_empty = true` is supplied via `resolve_variables_with_voice_memo`.
pub fn resolve_variables(input: &str, ctx: &VariableContext<'_>) -> String {
    resolve_variables_with_options(input, ctx, &VariableResolutionOptions::default())
}

/// Resolve all `{variable}` tokens with optional `{voiceMemoTranscript}` context and PR #146
/// missing-transcript clearing semantics (`replace_missing_voice_memo_with_empty`).
pub fn resolve_variables_with_voice_memo(
    input: &str,
    ctx: &VariableContext<'_>,
    voice_memo_transcript: Option<&str>,
    replace_missing_voice_memo_with_empty: bool,
) -> String {
    resolve_variables_with_options(
        input,
        ctx,
        &VariableResolutionOptions {
            voice_memo_transcript,
            replace_missing_voice_memo_with_empty,
            ..Default::default()
        },
    )
}

/// Full-featured variable resolver honoring Structured Person Shown titles (`{persons:title}`,
/// `{persons:titleFirst}`, `{persons:titleAfter}`), configurable `VariableListSeparatorSettings`,
/// user-configured `{initials}`, and `{voiceMemoTranscript}`.
pub fn resolve_variables_with_options(
    input: &str,
    ctx: &VariableContext<'_>,
    opts: &VariableResolutionOptions<'_>,
) -> String {
    if !input.contains('{') {
        return input.to_string();
    }
    static TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    let re = TOKEN_RE.get_or_init(|| {
        Regex::new(r"\{([A-Za-z0-9_]+)(?::([^}|]+))?(?:\|([^}]*))?\}").expect("valid regex")
    });

    re.replace_all(input, |caps: &regex::Captures<'_>| {
        let name = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let fmt = caps.get(2).map(|m| m.as_str());
        let fallback = caps.get(3).map(|m| m.as_str());

        if name.eq_ignore_ascii_case("voicememotranscript") {
            if let Some(text) = opts.voice_memo_transcript {
                return text.to_string();
            } else if let Some(fb) = fallback {
                return fb.to_string();
            } else if opts.replace_missing_voice_memo_with_empty {
                return String::new();
            } else {
                return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string();
            }
        }

        if let Some(val) = eval_variable(name, fmt, ctx, opts) {
            if val.trim().is_empty()
                && let Some(fb) = fallback
            {
                fb.to_string()
            } else {
                val
            }
        } else if let Some(fb) = fallback {
            fb.to_string()
        } else {
            // Preserve unrecognized tokens verbatim so user can spot typos
            caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string()
        }
    })
    .into_owned()
}

fn eval_variable(
    name: &str,
    fmt: Option<&str>,
    ctx: &VariableContext<'_>,
    opts: &VariableResolutionOptions<'_>,
) -> Option<String> {
    // Match variables (SwiftUI PR #189) are folder facts resolved before ordinary interpolation;
    // they only resolve when the batch looked up the folder's match setup.
    if let Some(val) = crate::sports_match_variables::SportsMatchVariables::eval(name, fmt, ctx.custom_vars) {
        return Some(val);
    }
    // Check photo metadata event before custom_vars only if non-empty; custom_vars overrides defaults
    if name.eq_ignore_ascii_case("event") && !ctx.metadata.event.trim().is_empty() {
        return Some(ctx.metadata.event.clone());
    }
    // Check user-defined custom variables (case-insensitive match)
    if let Some(val) = ctx.custom_vars.get(name) {
        return Some(val.clone());
    }
    if let Some((_, val)) = ctx
        .custom_vars
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
    {
        return Some(val.clone());
    }

    let captured_dt = parse_photo_datetime(
        ctx.metadata
            .date_created
            .as_deref()
            .or(ctx.technical.captured.as_deref()),
    );
    let now_dt = Local::now().naive_local();

    match name.to_ascii_lowercase().as_str() {
        "date" | "today" => Some(format_datetime(now_dt, fmt.unwrap_or("YYYY-MM-DD"))),
        "time" => Some(format_datetime(now_dt, fmt.unwrap_or("HH:mm:ss"))),
        "datecreated" | "datecaptured" | "captured" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(format_datetime(dt, fmt.unwrap_or("YYYY-MM-DD")))
        }
        "timecaptured" | "timecreated" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(format_datetime(dt, fmt.unwrap_or("HH:mm:ss")))
        }
        "year" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%Y").to_string())
        }
        "month" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%m").to_string())
        }
        "day" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%d").to_string())
        }
        "hour" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%H").to_string())
        }
        "minute" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%M").to_string())
        }
        "second" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%S").to_string())
        }
        "filename" => Some(
            ctx.photo_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string(),
        ),
        "filenamelower" => Some(
            ctx.photo_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase(),
        ),
        "filenameupper" => Some(
            ctx.photo_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_uppercase(),
        ),
        "filenamenoext" | "stem" => Some(
            ctx.photo_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string(),
        ),
        "ext" | "filetype" => Some(
            ctx.photo_path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_uppercase(),
        ),
        "folder" => Some(
            ctx.photo_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string(),
        ),
        "parentfolder" => Some(
            ctx.photo_path
                .parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string(),
        ),
        "camera" => Some(ctx.technical.camera.clone().unwrap_or_default()),
        "serial" => Some(ctx.technical.serial_number.clone().unwrap_or_default()),
        "lens" => Some(ctx.technical.lens.clone().unwrap_or_default()),
        "iso" => Some(
            ctx.technical
                .iso
                .map(|v| v.to_string())
                .unwrap_or_default(),
        ),
        "shutter" => Some(ctx.technical.shutter.clone().unwrap_or_default()),
        "aperture" => Some(ctx.technical.aperture.clone().unwrap_or_default()),
        "focallength" => Some(ctx.technical.focal_length.clone().unwrap_or_default()),
        "dimensions" => {
            if ctx.technical.width > 0 && ctx.technical.height > 0 {
                Some(format!("{}x{}", ctx.technical.width, ctx.technical.height))
            } else {
                Some(String::new())
            }
        }
        "megapixels" => {
            if ctx.technical.width > 0 && ctx.technical.height > 0 {
                let mp = (ctx.technical.width as f64 * ctx.technical.height as f64) / 1_000_000.0;
                Some(format!("{mp:.1} MP"))
            } else {
                Some(String::new())
            }
        }
        "persons" | "personshown" => {
            let default_sep = VariableListSeparatorSettings::default();
            let sep = opts.list_separators.unwrap_or(&default_sep);
            let empty_titles = HashMap::new();
            let titles = opts.person_titles.unwrap_or(&empty_titles);
            match fmt.map(|f| f.trim().to_ascii_lowercase()).as_deref() {
                Some("title") => Some(sep.format_person_titles(&ctx.metadata.person_shown, titles)),
                Some("titlefirst") => {
                    Some(sep.format_persons_title_first(&ctx.metadata.person_shown, titles))
                }
                Some("titleafter") => {
                    Some(sep.format_persons_title_after(&ctx.metadata.person_shown, titles))
                }
                _ => Some(sep.format_persons(&ctx.metadata.person_shown)),
            }
        }
        "personslefttoright" => Some(format_persons_sentence(&ctx.metadata.person_shown)),
        "personscount" => Some(ctx.metadata.person_shown.len().to_string()),
        "city" => Some(ctx.metadata.location_created.city.clone()),
        "state" => Some(ctx.metadata.location_created.state.clone()),
        "country" => Some(ctx.metadata.location_created.country.clone()),
        "countrycode" => Some(ctx.metadata.location_created.country_code.clone()),
        "sublocation" | "location" => Some(ctx.metadata.location_created.sublocation.clone()),
        "headline" => Some(ctx.metadata.headline.clone()),
        "description" | "caption" => Some(ctx.metadata.description.clone()),
        "creator" => Some(ctx.metadata.creators_semicolon()),
        "initials" => {
            if let Some(u) = opts.user_initials.map(str::trim).filter(|s| !s.is_empty()) {
                return Some(u.to_string());
            }
            let creator = ctx.metadata.creators_semicolon();
            let init: String = creator
                .split(|c: char| c.is_whitespace() || c == ';' || c == ',')
                .filter(|w| !w.is_empty())
                .filter_map(|w| w.chars().next())
                .map(|c| c.to_ascii_uppercase())
                .collect();
            Some(init)
        }
        "gps" => match fmt.map(|f| f.trim().to_ascii_lowercase()).as_deref() {
            Some("lat" | "latitude") => Some(
                ctx.metadata
                    .gps_latitude
                    .map(|v| format!("{v:.6}"))
                    .unwrap_or_default(),
            ),
            Some("lon" | "lng" | "longitude") => Some(
                ctx.metadata
                    .gps_longitude
                    .map(|v| format!("{v:.6}"))
                    .unwrap_or_default(),
            ),
            Some("city") => Some(ctx.metadata.location_created.city.clone()),
            Some("country") => Some(ctx.metadata.location_created.country.clone()),
            Some("countrycode") => Some(ctx.metadata.location_created.country_code.clone()),
            Some("state" | "provincestate") => Some(ctx.metadata.location_created.state.clone()),
            Some("sublocation" | "venue") => {
                Some(ctx.metadata.location_created.sublocation.clone())
            }
            _ => match (ctx.metadata.gps_latitude, ctx.metadata.gps_longitude) {
                (Some(lat), Some(lon)) => Some(format!("{lat:.6}, {lon:.6}")),
                _ => Some(String::new()),
            },
        },
        "field" => match fmt.map(|f| f.trim().to_ascii_lowercase()).as_deref() {
            Some("headline") => Some(ctx.metadata.headline.clone()),
            Some("title") => Some(ctx.metadata.title.clone()),
            Some("extendeddescription") => Some(ctx.metadata.extended_description.clone()),
            Some("description" | "caption") => Some(ctx.metadata.description.clone()),
            Some("city") => Some(ctx.metadata.location_created.city.clone()),
            Some("country") => Some(ctx.metadata.location_created.country.clone()),
            Some("sublocation" | "location") => Some(ctx.metadata.location_created.sublocation.clone()),
            Some("state" | "provincestate") => Some(ctx.metadata.location_created.state.clone()),
            Some("event") => Some(ctx.metadata.event.clone()),
            Some("credit") => Some(ctx.metadata.credit.clone()),
            Some("source") => Some(ctx.metadata.source.clone()),
            Some("creator" | "creators") => Some(ctx.metadata.creators_semicolon()),
            Some("copyright") => Some(ctx.metadata.copyright.clone()),
            Some("jobid") => Some(ctx.metadata.job_id.clone()),
            Some("instructions") => Some(ctx.metadata.instructions.clone()),
            Some("captionwriter" | "descriptionwriter") => Some(ctx.metadata.caption_writer.clone()),
            Some("creatorjobtitle") => Some(ctx.metadata.creator_job_title.clone()),
            Some("rightsusageterms" | "usageterms") => Some(ctx.metadata.rights_usage_terms.clone()),
            _ => None,
        },
        "copyright" => Some(ctx.metadata.copyright.clone()),
        "credit" => Some(ctx.metadata.credit.clone()),
        "source" => Some(ctx.metadata.source.clone()),
        "event" => Some(ctx.metadata.event.clone()),
        "instructions" => Some(ctx.metadata.instructions.clone()),
        "jobid" => Some(ctx.metadata.job_id.clone()),
        "captionwriter" => Some(ctx.metadata.caption_writer.clone()),
        "keywords" => {
            let default_sep = VariableListSeparatorSettings::default();
            let sep = opts.list_separators.unwrap_or(&default_sep);
            Some(sep.format_keywords(&ctx.metadata.keywords))
        }
        "rating" => Some(ctx.metadata.rating.to_string()),
        "label" | "colorlabel" => Some(
            ctx.metadata
                .color_label
                .xmp_value()
                .unwrap_or("")
                .to_string(),
        ),
        "seq" | "sequence" => {
            let width = fmt.and_then(|f| f.parse::<usize>().ok()).unwrap_or(1);
            Some(format!("{:0width$}", ctx.sequence_index))
        }
        _ => None,
    }
}

/// Rust-only `{personsLeftToRight}`: Person Shown as left-to-right prose in the caption
/// language or the custom Left-to-Right Names words (`"Fra venstre: A, B og C"`).
fn format_persons_sentence(persons: &[String]) -> String {
    let style = crate::caption_names::CaptionNameListStyle::current();
    crate::caption_names::format(persons, &style, true).unwrap_or_default()
}

/// Returns `true` when the production resolver expands `token` (a full `{…}` token, or the
/// sports `(number)` placeholder) instead of leaving it verbatim. Derived from `eval_variable`
/// itself so every supported variant — including `{persons:title}`, `{persons:titleFirst}`, and
/// `{persons:titleAfter}` (SwiftUI PR #168) — can never drift out of sync with the resolver.
pub fn is_recognized_variable_token(token: &str, custom_vars: &BTreeMap<String, String>) -> bool {
    static FULL_TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    let re = FULL_TOKEN_RE.get_or_init(|| {
        Regex::new(r"^\{([A-Za-z0-9_]+)(?::([^}|]+))?(?:\|([^}]*))?\}$").expect("valid regex")
    });
    if token == "(number)"
        || token.eq_ignore_ascii_case("{number}")
        || crate::sports_match_variables::SportsMatchVariables::is_match_token(token)
    {
        return true;
    }
    let Some(caps) = re.captures(token) else {
        return false;
    };
    let name = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    // A `|fallback` is substituted for unknown names, so such tokens never stay verbatim.
    if caps.get(3).is_some() || name.eq_ignore_ascii_case("voicememotranscript") {
        return true;
    }
    let metadata = PhotoMetadata::default();
    let technical = TechnicalMeta::default();
    let ctx = VariableContext {
        photo_path: Path::new(""),
        metadata: &metadata,
        technical: &technical,
        custom_vars,
        sequence_index: 1,
    };
    let fmt = caps.get(2).map(|m| m.as_str());
    eval_variable(name, fmt, &ctx, &VariableResolutionOptions::default()).is_some()
}

/// `{…}` tokens in `value` that no variable expands (typos such as `{flename}`), in
/// first-appearance order — such tokens would be written literally. Mirrors SwiftUI
/// `MetadataTemplatePlaceholderDetector.unrecognizedTokens` and skips structured JSON values.
pub fn unrecognized_variable_tokens(
    value: &str,
    custom_vars: &BTreeMap<String, String>,
) -> Vec<String> {
    static ANY_TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    let trimmed = value.trim_start();
    if !value.contains('{') || trimmed.starts_with('[') || trimmed.starts_with("{\"") {
        return Vec::new();
    }
    let re = ANY_TOKEN_RE.get_or_init(|| Regex::new(r"\{[^{}\s]*\}").expect("valid regex"));
    let mut out: Vec<String> = Vec::new();
    for m in re.find_iter(value) {
        let token = m.as_str();
        if !is_recognized_variable_token(token, custom_vars) && !out.iter().any(|t| t == token) {
            out.push(token.to_string());
        }
    }
    out
}

fn parse_photo_datetime(raw: Option<&str>) -> Option<NaiveDateTime> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    // 1) Try full RFC 3339 / ISO 8601 (handles trailing 'Z' UTC, fractional seconds, +/- offsets)
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.naive_utc());
    }
    // 2) Strip trailing 'Z', '+HH:MM'/' +HHMM', or '-HH:MM'/'-HHMM' (only after date portion index >= 10)
    let mut clean = s.trim_end_matches(['Z', 'z']).trim();
    if let Some(pos) = clean.rfind('+')
        && pos >= 10
    {
        clean = &clean[..pos];
    } else if clean.len() > 13 {
        let search_from = clean
            .char_indices()
            .find(|&(i, _)| i >= 11)
            .map(|(i, _)| i)
            .unwrap_or(clean.len());
        if let Some(rel) = clean[search_from..].rfind('-') {
            clean = &clean[..search_from + rel];
        }
    }
    // Strip fractional seconds (e.g. ".123456") if present in the time portion
    if let Some(dot) = clean.rfind('.')
        && dot >= 10
    {
        clean = &clean[..dot];
    }
    let clean = clean.trim();
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y:%m:%d %H:%M:%S",
        "%Y:%m:%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
        "%Y:%m:%d %H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(clean, fmt) {
            return Some(dt);
        }
    }
    let date_prefix: String = clean.chars().take(10).collect();
    for fmt in ["%Y-%m-%d", "%Y:%m:%d", "%Y%m%d"] {
        if let Ok(d) = NaiveDate::parse_from_str(&date_prefix, fmt) {
            return d.and_hms_opt(0, 0, 0);
        }
    }
    None
}

/// Single-pass cursor-advancing date formatter (prevents self-reproducing literal replacement loops).
fn format_datetime(dt: NaiveDateTime, pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 8);
    let bytes = pattern.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &pattern[i..];
        if rest.starts_with("YYYY") || rest.starts_with("yyyy") {
            out.push_str(&dt.format("%Y").to_string());
            i += 4;
        } else if rest.starts_with("YY") || rest.starts_with("yy") {
            out.push_str(&dt.format("%y").to_string());
            i += 2;
        } else if rest.starts_with("MMMM") {
            out.push_str(&dt.format("%B").to_string());
            i += 4;
        } else if rest.starts_with("MMM") {
            out.push_str(&dt.format("%b").to_string());
            i += 3;
        } else if rest.starts_with("MM") {
            out.push_str(&dt.format("%m").to_string());
            i += 2;
        } else if rest.starts_with("DD") || rest.starts_with("dd") {
            out.push_str(&dt.format("%d").to_string());
            i += 2;
        } else if rest.starts_with("HH") {
            out.push_str(&dt.format("%H").to_string());
            i += 2;
        } else if rest.starts_with("mm") {
            out.push_str(&dt.format("%M").to_string());
            i += 2;
        } else if rest.starts_with("ss") {
            out.push_str(&dt.format("%S").to_string());
            i += 2;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// How a template field merges with existing photo metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FieldApplyMode {
    #[default]
    Replace,
    Append,
    SkipIfEmpty,
}

impl FieldApplyMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Replace => tr!("Replace"),
            Self::Append => tr!("Append"),
            Self::SkipIfEmpty => tr!("Keep Existing"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Replace => Self::Append,
            Self::Append => Self::SkipIfEmpty,
            Self::SkipIfEmpty => Self::Replace,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Reusable IPTC/XMP metadata template supporting `{variable}` interpolation across all IPTC fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MetadataTemplate {
    /// SwiftUI `MetadataTemplate.id`: the template's file name in the shared library.
    pub id: String,
    pub name: String,
    pub headline: String,
    pub headline_mode: FieldApplyMode,
    pub description: String,
    pub description_mode: FieldApplyMode,
    pub keywords: Vec<String>,
    pub append_keywords: bool,
    pub person_shown: Vec<String>,
    pub append_persons: bool,
    pub creators: Vec<String>,
    pub copyright: String,
    pub rights_usage_terms: String,
    pub credit: String,
    pub source: String,
    pub event: String,
    pub instructions: String,
    pub job_id: String,
    pub caption_writer: String,
    pub creator_job_title: String,
    pub location_created: LocationInfo,
    pub location_shown: LocationInfo,
    #[serde(default)]
    pub gps_latitude: Option<f64>,
    #[serde(default)]
    pub gps_longitude: Option<f64>,
    pub contact: CreatorContactInfo,
    pub digital_source_type: DigitalSourceType,
    pub rating: Option<u8>,
    pub color_label: Option<ColorLabel>,
    /// Optional assigned keyboard shortcut slot (`1..=9`), triggered globally via `Control + 1..9`.
    #[serde(default)]
    pub shortcut_slot: Option<u8>,
    /// When true (default for newly created templates, PR #162), applying the template resolves
    /// variables immediately and records tracked variable provenance in `.photo_metadata/`.
    #[serde(default = "default_true")]
    pub process_instantly: bool,
    /// Optional per-field conditional prefix/suffix overrides (keyed by `"description"`,
    /// `"extended_description"`), preserved even when `process_instantly == false` (PR #165).
    #[serde(default)]
    pub field_affix_overrides: BTreeMap<String, Vec<VariableAffixRule>>,
}

impl Default for MetadataTemplate {
    fn default() -> Self {
        Self {
            id: crate::swift_codable::new_uuid(),
            name: String::new(),
            headline: String::new(),
            headline_mode: FieldApplyMode::Replace,
            description: String::new(),
            description_mode: FieldApplyMode::Replace,
            keywords: Vec::new(),
            append_keywords: false,
            person_shown: Vec::new(),
            append_persons: false,
            creators: Vec::new(),
            copyright: String::new(),
            rights_usage_terms: String::new(),
            credit: String::new(),
            source: String::new(),
            event: String::new(),
            instructions: String::new(),
            job_id: String::new(),
            caption_writer: String::new(),
            creator_job_title: String::new(),
            location_created: LocationInfo::default(),
            location_shown: LocationInfo::default(),
            gps_latitude: None,
            gps_longitude: None,
            contact: CreatorContactInfo::default(),
            digital_source_type: DigitalSourceType::None,
            rating: None,
            color_label: None,
            shortcut_slot: None,
            process_instantly: true,
            field_affix_overrides: BTreeMap::new(),
        }
    }
}

impl MetadataTemplate {
    pub fn from_metadata(name: String, meta: &PhotoMetadata) -> Self {
        Self {
            id: crate::swift_codable::new_uuid(),
            name,
            headline: meta.headline.clone(),
            headline_mode: FieldApplyMode::Replace,
            description: meta.description.clone(),
            description_mode: FieldApplyMode::Replace,
            keywords: meta.keywords.clone(),
            append_keywords: true,
            person_shown: meta.person_shown.clone(),
            append_persons: true,
            creators: meta.creators.clone(),
            copyright: meta.copyright.clone(),
            rights_usage_terms: meta.rights_usage_terms.clone(),
            credit: meta.credit.clone(),
            source: meta.source.clone(),
            event: meta.event.clone(),
            instructions: meta.instructions.clone(),
            job_id: meta.job_id.clone(),
            caption_writer: meta.caption_writer.clone(),
            creator_job_title: meta.creator_job_title.clone(),
            location_created: meta.location_created.clone(),
            location_shown: meta.location_shown.clone(),
            gps_latitude: meta.gps_latitude,
            gps_longitude: meta.gps_longitude,
            contact: meta.contact.clone(),
            digital_source_type: meta.digital_source_type,
            rating: if meta.rating > 0 { Some(meta.rating) } else { None },
            color_label: if meta.color_label != ColorLabel::None {
                Some(meta.color_label)
            } else {
                None
            },
            shortcut_slot: None,
            process_instantly: true,
            field_affix_overrides: BTreeMap::new(),
        }
    }

    /// True if any template field contains an unexpanded `{variable}` or `(number)` token.
    pub fn has_unresolved_variables(&self) -> bool {
        let has = |s: &str| (s.contains('{') && s.contains('}')) || s.contains("(number)");
        has(&self.headline)
            || has(&self.description)
            || has(&self.copyright)
            || has(&self.rights_usage_terms)
            || has(&self.credit)
            || has(&self.source)
            || has(&self.event)
            || has(&self.instructions)
            || has(&self.job_id)
            || has(&self.caption_writer)
            || has(&self.creator_job_title)
            || has(&self.location_created.city)
            || has(&self.location_created.state)
            || has(&self.location_created.country)
            || has(&self.location_created.sublocation)
            || has(&self.location_shown.city)
            || has(&self.location_shown.country)
            || self.keywords.iter().any(|k| has(k))
            || self.person_shown.iter().any(|p| has(p))
            || self.creators.iter().any(|c| has(c))
    }

    /// Apply this template onto `target`, expanding all `{variables}` using default options.
    pub fn apply_to(
        &self,
        target: &mut PhotoMetadata,
        photo_path: &Path,
        technical: &TechnicalMeta,
        custom_vars: &BTreeMap<String, String>,
        sequence_index: usize,
    ) {
        let empty_titles = HashMap::new();
        let default_seps = VariableListSeparatorSettings::default();
        let _ = self.apply_to_with_provenance(
            target,
            photo_path,
            technical,
            custom_vars,
            sequence_index,
            "",
            None,
            &empty_titles,
            &default_seps,
            &[],
            None,
        );
    }

    /// Apply this template onto `target` with full PR #162–#165 semantics:
    /// - Resolves location, event, jobId, and list fields FIRST (seeding `working_reference`)
    ///   so `{field:city}` in Headline or Description always sees freshly resolved values.
    /// - Comma-delimited list fields (`keywords`, `person_shown`) use default list separators so
    ///   custom prose final separators like `" og "` never merge list tags (PR #164).
    /// - Prose fields (`description`) honor conditional non-empty affixes + per-field template overrides.
    /// - Returns updated `MetadataVariableProvenance` tracking every resolved variable span.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_to_with_provenance(
        &self,
        target: &mut PhotoMetadata,
        photo_path: &Path,
        technical: &TechnicalMeta,
        custom_vars: &BTreeMap<String, String>,
        sequence_index: usize,
        initials: &str,
        voice_memo_transcript: Option<&str>,
        person_titles: &HashMap<String, String>,
        list_separators: &VariableListSeparatorSettings,
        global_affixes: &[VariableAffixRule],
        existing_provenance: Option<&MetadataVariableProvenance>,
    ) -> MetadataVariableProvenance {
        let mut prov = existing_provenance.cloned().unwrap_or_default();
        let default_seps = VariableListSeparatorSettings::default();
        let resolve_now = self.process_instantly || !self.has_unresolved_variables();

        // Seed working_reference from target before resolving fields in dependency order (PR #165).
        let mut working = target.clone();

        // 1) Location, GPS, list fields, and non-prose scalar fields first
        if let (Some(lat), Some(lon)) = (self.gps_latitude, self.gps_longitude) {
            target.gps_latitude = Some(lat);
            target.gps_longitude = Some(lon);
            working.gps_latitude = Some(lat);
            working.gps_longitude = Some(lon);
        }

        let resolve_scalar = |raw: &str,
                              field_key: &str,
                              working_ref: &PhotoMetadata,
                              prov_out: &mut MetadataVariableProvenance,
                              apply_affixes: bool|
         -> String {
            if !resolve_now {
                prov_out.set_field_provenance(field_key, None);
                return raw.to_string();
            }
            let overrides = self.field_affix_overrides.get(field_key).map(|v| v.as_slice());
            let span_ctx = VariableSpanResolutionContext {
                photo_path,
                metadata: working_ref,
                technical,
                custom_vars,
                sequence_index,
                initials,
                voice_memo_transcript,
                person_titles,
                list_separators,
                global_affixes,
                field_affix_overrides: overrides,
                apply_affixes,
                template_name: (!self.name.trim().is_empty()).then_some(self.name.as_str()),
                recompute_point_in_time_tokens: true,
            };
            let (text, field_prov) = VariableSpanResolver::resolve_template(raw, &span_ctx);
            prov_out.set_field_provenance(field_key, Some(field_prov));
            text
        };

        // Location Created (tracked fields)
        if !self.location_created.sublocation.trim().is_empty() {
            let v = resolve_scalar(&self.location_created.sublocation, "sublocation", &working, &mut prov, false);
            target.location_created.sublocation = v.clone();
            working.location_created.sublocation = v;
        }
        if !self.location_created.city.trim().is_empty() {
            let v = resolve_scalar(&self.location_created.city, "city", &working, &mut prov, false);
            target.location_created.city = v.clone();
            working.location_created.city = v;
        }
        if !self.location_created.state.trim().is_empty() {
            let v = resolve_scalar(&self.location_created.state, "state", &working, &mut prov, false);
            target.location_created.state = v.clone();
            working.location_created.state = v;
        }
        if !self.location_created.country.trim().is_empty() {
            let v = resolve_scalar(&self.location_created.country, "country", &working, &mut prov, false);
            target.location_created.country = v.clone();
            working.location_created.country = v;
        }
        if !self.location_created.country_code.trim().is_empty() {
            let vctx = VariableContext {
                photo_path,
                metadata: &working,
                technical,
                custom_vars,
                sequence_index,
            };
            let v = if resolve_now {
                resolve_variables(&self.location_created.country_code, &vctx)
            } else {
                self.location_created.country_code.clone()
            };
            target.location_created.country_code = v.clone();
            working.location_created.country_code = v;
        }

        // Location Shown
        {
            let vctx = VariableContext {
                photo_path,
                metadata: &working,
                technical,
                custom_vars,
                sequence_index,
            };
            if resolve_now {
                apply_location(&mut target.location_shown, &self.location_shown, &vctx);
            } else {
                if !self.location_shown.sublocation.trim().is_empty() {
                    target.location_shown.sublocation = self.location_shown.sublocation.clone();
                }
                if !self.location_shown.city.trim().is_empty() {
                    target.location_shown.city = self.location_shown.city.clone();
                }
                if !self.location_shown.state.trim().is_empty() {
                    target.location_shown.state = self.location_shown.state.clone();
                }
                if !self.location_shown.country.trim().is_empty() {
                    target.location_shown.country = self.location_shown.country.clone();
                }
                if !self.location_shown.country_code.trim().is_empty() {
                    target.location_shown.country_code = self.location_shown.country_code.clone();
                }
            }
            working.location_shown = target.location_shown.clone();
        }

        // Comma-delimited list fields use `.default` list separators (PR #164)
        {
            let working_snap = working.clone();
            let vctx = VariableContext {
                photo_path,
                metadata: &working_snap,
                technical,
                custom_vars,
                sequence_index,
            };
            let list_opts = VariableResolutionOptions {
                voice_memo_transcript,
                replace_missing_voice_memo_with_empty: false,
                person_titles: Some(person_titles),
                list_separators: Some(&default_seps),
                user_initials: (!initials.trim().is_empty()).then_some(initials.trim()),
            };
            if !self.keywords.is_empty() {
                if !self.append_keywords {
                    target.keywords.clear();
                }
                for kw in &self.keywords {
                    let resolved = if resolve_now {
                        resolve_variables_with_options(kw, &vctx, &list_opts)
                    } else {
                        kw.clone()
                    };
                    target.add_keyword(&resolved);
                }
                working.keywords = target.keywords.clone();
            }
            if !self.person_shown.is_empty() {
                if !self.append_persons {
                    target.person_shown.clear();
                }
                for p in &self.person_shown {
                    let resolved = if resolve_now {
                        resolve_variables_with_options(p, &vctx, &list_opts)
                    } else {
                        p.clone()
                    };
                    target.add_person(&resolved);
                }
                // Names the photo already listed twice are saved once (SwiftUI d1e9d8ff).
                let mut seen = std::collections::HashSet::new();
                target.person_shown.retain(|p| seen.insert(p.clone()));
                working.person_shown = target.person_shown.clone();
            }
            if !self.creators.is_empty() {
                target.creators = self
                    .creators
                    .iter()
                    .map(|c| {
                        if resolve_now {
                            resolve_variables_with_options(c, &vctx, &list_opts)
                        } else {
                            c.clone()
                        }
                    })
                    .filter(|c| !c.trim().is_empty())
                    .collect();
                working.creators = target.creators.clone();
            }
        }

        if !self.event.trim().is_empty() {
            let v = resolve_scalar(&self.event, "event", &working, &mut prov, false);
            target.event = v.clone();
            working.event = v;
        }
        if !self.job_id.trim().is_empty() {
            let v = resolve_scalar(&self.job_id, "job_id", &working, &mut prov, false);
            target.job_id = v.clone();
            working.job_id = v;
        }
        if !self.copyright.trim().is_empty() {
            let v = resolve_scalar(&self.copyright, "copyright", &working, &mut prov, false);
            target.copyright = v.clone();
            working.copyright = v;
        }
        if !self.rights_usage_terms.trim().is_empty() {
            let v = resolve_scalar(&self.rights_usage_terms, "rights_usage_terms", &working, &mut prov, false);
            target.rights_usage_terms = v.clone();
            working.rights_usage_terms = v;
        }
        if !self.credit.trim().is_empty() {
            let v = resolve_scalar(&self.credit, "credit", &working, &mut prov, false);
            target.credit = v.clone();
            working.credit = v;
        }
        if !self.source.trim().is_empty() {
            let v = resolve_scalar(&self.source, "source", &working, &mut prov, false);
            target.source = v.clone();
            working.source = v;
        }
        if !self.instructions.trim().is_empty() {
            let v = resolve_scalar(&self.instructions, "instructions", &working, &mut prov, false);
            target.instructions = v.clone();
            working.instructions = v;
        }
        if !self.caption_writer.trim().is_empty() {
            let v = resolve_scalar(&self.caption_writer, "caption_writer", &working, &mut prov, false);
            target.caption_writer = v.clone();
            working.caption_writer = v;
        }
        if !self.creator_job_title.trim().is_empty() {
            let v = resolve_scalar(&self.creator_job_title, "creator_job_title", &working, &mut prov, false);
            target.creator_job_title = v.clone();
            working.creator_job_title = v;
        }

        // 2) Headline (after location/event/jobId so `{field:city}` sees fresh values)
        if !self.headline.trim().is_empty() {
            let before = target.headline.clone();
            let resolved = resolve_scalar(&self.headline, "headline", &working, &mut prov, false);
            apply_text_field(&mut target.headline, resolved, self.headline_mode);
            if self.headline_mode == FieldApplyMode::SkipIfEmpty && !before.trim().is_empty() {
                // Existing text kept; keep existing provenance.
                prov.set_field_provenance(
                    "headline",
                    existing_provenance.and_then(|p| p.field_provenance("headline").cloned()),
                );
            } else if self.headline_mode == FieldApplyMode::Append && !before.trim().is_empty() {
                // Shift newly resolved headline spans by the appended prefix length (`before.trim() + " "`)
                let shift = before.trim().len() + 1;
                if let Some(mut fp) = prov.field_provenance("headline").cloned() {
                    for s in &mut fp.spans {
                        s.location += shift;
                    }
                    fp.last_resolved_text = target.headline.clone();
                    // Also preserve any existing spans in `before`
                    if let Some(prev_fp) = existing_provenance
                        .and_then(|p| p.field_provenance("headline"))
                        .and_then(|p| p.normalized_for_authoritative_text(before.trim()))
                    {
                        let mut combined = prev_fp.spans;
                        combined.extend(fp.spans);
                        prov.set_field_provenance(
                            "headline",
                            Some(crate::variable_provenance::FieldVariableProvenance::new(
                                target.headline.clone(),
                                combined,
                            )),
                        );
                    } else {
                        prov.set_field_provenance("headline", Some(fp));
                    }
                }
            }
            working.headline = target.headline.clone();
        }

        // 3) Description (prose field with conditional affixes + per-field overrides)
        if !self.description.trim().is_empty() {
            let before = target.description.clone();
            let resolved = resolve_scalar(&self.description, "description", &working, &mut prov, true);
            apply_text_field(&mut target.description, resolved, self.description_mode);
            if self.description_mode == FieldApplyMode::SkipIfEmpty && !before.trim().is_empty() {
                prov.set_field_provenance(
                    "description",
                    existing_provenance.and_then(|p| p.field_provenance("description").cloned()),
                );
            } else if self.description_mode == FieldApplyMode::Append && !before.trim().is_empty() {
                let shift = before.trim().len() + 1;
                if let Some(mut fp) = prov.field_provenance("description").cloned() {
                    for s in &mut fp.spans {
                        s.location += shift;
                    }
                    fp.last_resolved_text = target.description.clone();
                    if let Some(prev_fp) = existing_provenance
                        .and_then(|p| p.field_provenance("description"))
                        .and_then(|p| p.normalized_for_authoritative_text(before.trim()))
                    {
                        let mut combined = prev_fp.spans;
                        combined.extend(fp.spans);
                        prov.set_field_provenance(
                            "description",
                            Some(crate::variable_provenance::FieldVariableProvenance::new(
                                target.description.clone(),
                                combined,
                            )),
                        );
                    } else {
                        prov.set_field_provenance("description", Some(fp));
                    }
                }
            }
            working.description = target.description.clone();
        }

        // Contact block
        let ctx = VariableContext {
            photo_path,
            metadata: &working,
            technical,
            custom_vars,
            sequence_index,
        };
        if !self.contact.is_empty() {
            let res_c = |s: &str| {
                if resolve_now {
                    resolve_variables(s, &ctx)
                } else {
                    s.to_string()
                }
            };
            if !self.contact.address.trim().is_empty() {
                target.contact.address = res_c(&self.contact.address);
            }
            if !self.contact.city.trim().is_empty() {
                target.contact.city = res_c(&self.contact.city);
            }
            if !self.contact.region.trim().is_empty() {
                target.contact.region = res_c(&self.contact.region);
            }
            if !self.contact.postal_code.trim().is_empty() {
                target.contact.postal_code = res_c(&self.contact.postal_code);
            }
            if !self.contact.country.trim().is_empty() {
                target.contact.country = res_c(&self.contact.country);
            }
            if !self.contact.email.trim().is_empty() {
                target.contact.email = res_c(&self.contact.email);
            }
            if !self.contact.phone.trim().is_empty() {
                target.contact.phone = res_c(&self.contact.phone);
            }
            if !self.contact.website.trim().is_empty() {
                target.contact.website = res_c(&self.contact.website);
            }
        }
        if self.digital_source_type != DigitalSourceType::None {
            target.digital_source_type = self.digital_source_type;
        }
        if let Some(r) = self.rating {
            target.rating = r.min(5);
        }
        if let Some(lbl) = self.color_label {
            target.color_label = lbl;
        }
        target.has_saved_metadata = target.has_descriptive_content();
        prov
    }
}

fn apply_text_field(dst: &mut String, resolved: String, mode: FieldApplyMode) {
    match mode {
        FieldApplyMode::Replace => *dst = resolved,
        FieldApplyMode::Append => {
            if dst.trim().is_empty() {
                *dst = resolved;
            } else {
                *dst = format!("{} {}", dst.trim(), resolved);
            }
        }
        FieldApplyMode::SkipIfEmpty => {
            if dst.trim().is_empty() {
                *dst = resolved;
            }
        }
    }
}

fn apply_location(dst: &mut LocationInfo, src: &LocationInfo, ctx: &VariableContext<'_>) {
    if !src.sublocation.trim().is_empty() {
        dst.sublocation = resolve_variables(&src.sublocation, ctx);
    }
    if !src.city.trim().is_empty() {
        dst.city = resolve_variables(&src.city, ctx);
    }
    if !src.state.trim().is_empty() {
        dst.state = resolve_variables(&src.state, ctx);
    }
    if !src.country.trim().is_empty() {
        dst.country = resolve_variables(&src.country, ctx);
    }
    if !src.country_code.trim().is_empty() {
        dst.country_code = resolve_variables(&src.country_code, ctx);
    }
}

/// Resolve all `{variables}` already typed inside a photo's own metadata fields.
pub fn resolve_metadata_in_place(
    meta: &mut PhotoMetadata,
    photo_path: &Path,
    technical: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
    sequence_index: usize,
) {
    let _ = resolve_metadata_in_place_with_voice_memo(
        meta,
        photo_path,
        technical,
        custom_vars,
        sequence_index,
        None,
    );
}

/// Resolve all `{variables}` inside `meta` with validated `{voiceMemoTranscript}` support
/// (replacing missing transcripts cleanly with `""` while enforcing prose-only destinations).
pub fn resolve_metadata_in_place_with_voice_memo(
    meta: &mut PhotoMetadata,
    photo_path: &Path,
    technical: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
    sequence_index: usize,
    voice_memo_transcript: Option<&str>,
) -> Result<(), VoiceMemoTranscriptError> {
    if VoiceMemoTranscriptPolicy::requires_voice_memo_transcript(meta) {
        let _ = VoiceMemoTranscriptPolicy::validate_destinations(meta)?;
    }
    let snapshot = meta.clone();
    let ctx = VariableContext {
        photo_path,
        metadata: &snapshot,
        technical,
        custom_vars,
        sequence_index,
    };
    let res = |s: &str| resolve_variables_with_voice_memo(s, &ctx, voice_memo_transcript, true);

    meta.headline = res(&meta.headline);
    meta.description = res(&meta.description);
    meta.copyright = res(&meta.copyright);
    meta.rights_usage_terms = res(&meta.rights_usage_terms);
    meta.credit = res(&meta.credit);
    meta.source = res(&meta.source);
    meta.event = res(&meta.event);
    meta.instructions = res(&meta.instructions);
    meta.job_id = res(&meta.job_id);
    meta.caption_writer = res(&meta.caption_writer);
    meta.creator_job_title = res(&meta.creator_job_title);
    meta.creators = meta.creators.iter().map(|c| res(c)).collect();
    meta.keywords = meta.keywords.iter().map(|k| res(k)).collect();
    meta.person_shown = meta.person_shown.iter().map(|p| res(p)).collect();
    meta.location_created.city = res(&meta.location_created.city);
    meta.location_created.state = res(&meta.location_created.state);
    meta.location_created.country = res(&meta.location_created.country);
    meta.location_created.country_code = res(&meta.location_created.country_code);
    meta.location_created.sublocation = res(&meta.location_created.sublocation);
    meta.location_shown.city = res(&meta.location_shown.city);
    meta.location_shown.state = res(&meta.location_shown.state);
    meta.location_shown.country = res(&meta.location_shown.country);
    meta.location_shown.country_code = res(&meta.location_shown.country_code);
    meta.location_shown.sublocation = res(&meta.location_shown.sublocation);
    meta.contact.city = res(&meta.contact.city);
    meta.contact.country = res(&meta.contact.country);
    meta.contact.email = res(&meta.contact.email);
    meta.contact.phone = res(&meta.contact.phone);
    meta.contact.website = res(&meta.contact.website);
    Ok(())
}

/// Assign a `Control + 1..9` shortcut slot to `templates[tpl_idx]`, clearing that slot from any
/// other template so every slot uniquely maps to at most one template.
pub fn assign_template_shortcut(
    templates: &mut [MetadataTemplate],
    tpl_idx: usize,
    slot: Option<u8>,
) {
    let valid_slot = slot.filter(|&s| (1..=9).contains(&s));
    if let Some(s) = valid_slot {
        for (i, t) in templates.iter_mut().enumerate() {
            if i != tpl_idx && t.shortcut_slot == Some(s) {
                t.shortcut_slot = None;
            }
        }
    }
    if let Some(t) = templates.get_mut(tpl_idx) {
        t.shortcut_slot = valid_slot;
    }
}

/// Find the template index explicitly assigned to `Control + slot` (`1..=9`).
pub fn find_template_for_shortcut(templates: &[MetadataTemplate], slot: u8) -> Option<usize> {
    if !(1..=9).contains(&slot) {
        return None;
    }
    templates.iter().position(|t| t.shortcut_slot == Some(slot))
}

/// Versioned backup envelope for exporting/importing templates (compatible with SwiftUI backup workflow).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplatesBackup {
    pub version: u32,
    pub templates: Vec<MetadataTemplate>,
    #[serde(default)]
    pub custom_vars: BTreeMap<String, String>,
}

/// Writes SwiftUI's `AagedalTemplates.json` bundle, which has no place for custom variables.
pub fn export_templates_to_path(
    path: &Path,
    templates: &[MetadataTemplate],
    _custom_vars: &BTreeMap<String, String>,
) -> std::io::Result<()> {
    let json = crate::swift_templates::metadata_library().bundle_json(templates, None);
    crate::swift_codable::write_atomic(path, json.as_bytes())
}

/// Reads SwiftUI's `AagedalTemplates.json` bundle, or an older Rust export.
pub fn import_templates_from_path(
    path: &Path,
) -> std::io::Result<(Vec<MetadataTemplate>, Option<BTreeMap<String, String>>)> {
    let text = std::fs::read_to_string(path)?;
    if let Some(templates) = crate::swift_templates::read_metadata_bundle(&text) {
        return Ok((templates, None));
    }
    if let Ok(backup) = serde_json::from_str::<TemplatesBackup>(&text) {
        return Ok((
            backup.templates,
            if backup.custom_vars.is_empty() {
                None
            } else {
                Some(backup.custom_vars)
            },
        ));
    }
    let list: Vec<MetadataTemplate> = serde_json::from_str(&text)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok((list, None))
}

/// Cross-platform config directory (`~/.config/aagedal-photo-agent` on Linux,
/// `~/Library/Application Support/aagedal-photo-agent` on macOS).
/// The Rust app's own state folder (`~/Library/Application Support/aagedal-photo-agent` on
/// macOS). Redirected under `AAGEDAL_PHOTO_AGENT_DATA_DIR` like every other store, so test and
/// dev runs never touch the real folder.
pub fn app_config_dir() -> PathBuf {
    crate::app_paths::rust_state_dir()
}

pub fn load_custom_variables() -> BTreeMap<String, String> {
    let path = app_config_dir().join("variables.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&text)
    {
        return map;
    }
    let mut defaults = BTreeMap::new();
    defaults.insert("agency".to_string(), "Editorial Desk".to_string());
    defaults.insert("event".to_string(), "Press Assignment".to_string());
    defaults.insert("venue".to_string(), "Main Hall".to_string());
    defaults
}

pub fn save_custom_variables(vars: &BTreeMap<String, String>) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(vars) {
        let _ = std::fs::write(dir.join("variables.json"), json);
    }
}

/// Metadata templates from the library shared with SwiftUI (`Templates/<UUID>.json`); the
/// defaults while it is empty. The old `templates.json` is imported into it once.
pub fn load_templates() -> Vec<MetadataTemplate> {
    let list = crate::swift_templates::metadata_library().load();
    if list.is_empty() {
        return default_templates();
    }
    list
}

pub fn save_templates(templates: &[MetadataTemplate]) {
    if let Err(err) = crate::swift_templates::metadata_library().save(templates) {
        eprintln!("Could not save metadata templates: {err:#}");
    }
}

pub fn default_templates() -> Vec<MetadataTemplate> {
    vec![
        MetadataTemplate {
            name: "Press / News Desk".to_string(),
            headline: "{event}".to_string(),
            description: "{dateCaptured:YYYY-MM-DD}, {city}: {personsLeftToRight}. Photo: {creator} / {agency}"
                .to_string(),
            keywords: vec!["editorial".to_string(), "news".to_string()],
            append_keywords: true,
            copyright: "© {year} {creator} / {agency}".to_string(),
            rights_usage_terms: "Editorial use only".to_string(),
            credit: "{agency}".to_string(),
            source: "{agency}".to_string(),
            digital_source_type: DigitalSourceType::DigitalCapture,
            description_mode: FieldApplyMode::Replace,
            ..Default::default()
        },
        MetadataTemplate {
            name: "Date & People Caption".to_string(),
            description: "{dateCaptured:YYYY-MM-DD} {city}: {persons}".to_string(),
            append_keywords: true,
            digital_source_type: DigitalSourceType::DigitalCapture,
            description_mode: FieldApplyMode::Replace,
            ..Default::default()
        },
        MetadataTemplate {
            name: "Digital Capture Tag Only".to_string(),
            append_keywords: true,
            digital_source_type: DigitalSourceType::DigitalCapture,
            description_mode: FieldApplyMode::SkipIfEmpty,
            ..Default::default()
        },
    ]
}

/// Sidebar favorites. SwiftUI's `favoriteFolders` list is shared live; `favorites.json` is the
/// fallback, copied into `favoriteFolders` the first time SwiftUI has none.
pub fn load_favorites() -> Vec<PathBuf> {
    let swift = crate::swift_settings::bridge();
    if let Some(list) = swift.favorite_folders() {
        return list;
    }
    let path = app_config_dir().join("favorites.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<PathBuf>>(&text)
        && !list.is_empty()
    {
        if let Err(err) = swift.set_favorite_folders(&list) {
            eprintln!("Could not share favorites with Photo Agent (SwiftUI): {err:#}");
        }
        return list;
    }
    let mut favs = Vec::new();
    if let Some(p) = dirs::picture_dir() {
        favs.push(p);
    }
    if let Some(d) = dirs::download_dir() {
        favs.push(d);
    }
    if let Some(desk) = dirs::desktop_dir() {
        favs.push(desk);
    }
    if let Some(home) = dirs::home_dir() {
        if !favs.contains(&home) {
            favs.push(home);
        }
    }
    favs
}

pub fn save_favorites(favorites: &[PathBuf]) {
    if let Err(err) = crate::swift_settings::bridge().set_favorite_folders(favorites) {
        eprintln!("Could not share favorites with Photo Agent (SwiftUI): {err:#}");
    }
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(favorites) {
        let _ = std::fs::write(dir.join("favorites.json"), json);
    }
}

/// Hierarchical structured keyword category (Photo Mechanic / Aagedal Photo Agent style).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeywordCategory {
    pub name: String,
    pub tags: Vec<String>,
}

pub fn default_keyword_tree() -> Vec<KeywordCategory> {
    vec![
        KeywordCategory {
            name: "News".to_string(),
            tags: vec![
                "politics".to_string(),
                "parliament".to_string(),
                "press conference".to_string(),
                "breaking news".to_string(),
                "economy".to_string(),
                "demonstration".to_string(),
            ],
        },
        KeywordCategory {
            name: "Sports".to_string(),
            tags: vec![
                "football".to_string(),
                "skiing".to_string(),
                "athletics".to_string(),
                "handball".to_string(),
                "cycling".to_string(),
                "celebration".to_string(),
            ],
        },
        KeywordCategory {
            name: "Culture".to_string(),
            tags: vec![
                "concert".to_string(),
                "festival".to_string(),
                "awards".to_string(),
                "red carpet".to_string(),
                "theater".to_string(),
                "interview".to_string(),
            ],
        },
        KeywordCategory {
            name: "Editorial".to_string(),
            tags: vec![
                "editorial".to_string(),
                "feature".to_string(),
                "portrait".to_string(),
                "documentary".to_string(),
                "outdoor".to_string(),
                "night".to_string(),
            ],
        },
    ]
}

pub fn load_keyword_tree() -> Vec<KeywordCategory> {
    let path = app_config_dir().join("keyword_tree.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<KeywordCategory>>(&text)
        && !list.is_empty()
    {
        return list;
    }
    default_keyword_tree()
}

pub fn save_keyword_tree(tree: &[KeywordCategory]) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(tree) {
        let _ = std::fs::write(dir.join("keyword_tree.json"), json);
    }
}

/// Official IPTC NewsCodes Media Topics (offline bundled editorial taxonomy, all 17 top-level categories).
#[derive(Debug, Clone, Copy)]
pub struct MediaTopicGroup {
    pub code: &'static str,
    pub name: &'static str,
    pub topics: &'static [(&'static str, &'static str)], // (code, label)
}

pub const IPTC_MEDIA_TOPICS: &[MediaTopicGroup] = &[
    MediaTopicGroup {
        code: "01000000",
        name: "Arts, Culture & Entertainment",
        topics: &[
            ("01001000", "cinema"),
            ("01011000", "music"),
            ("01017000", "theatre"),
            ("01004000", "festival"),
            ("01022000", "culture"),
            ("01016000", "television"),
        ],
    },
    MediaTopicGroup {
        code: "02000000",
        name: "Crime, Law & Justice",
        topics: &[
            ("02001000", "crime"),
            ("02002000", "court"),
            ("02003000", "police"),
            ("02006000", "justice"),
            ("02008000", "trial"),
        ],
    },
    MediaTopicGroup {
        code: "03000000",
        name: "Disaster & Emergency",
        topics: &[
            ("03001000", "accident"),
            ("03004000", "fire"),
            ("03005000", "flood"),
            ("03010000", "emergency"),
            ("03015000", "rescue"),
        ],
    },
    MediaTopicGroup {
        code: "04000000",
        name: "Economy & Business",
        topics: &[
            ("04005000", "energy"),
            ("04008000", "economy"),
            ("04009000", "markets"),
            ("04016000", "business"),
            ("04017000", "finance"),
        ],
    },
    MediaTopicGroup {
        code: "05000000",
        name: "Education",
        topics: &[
            ("05005000", "school"),
            ("05007000", "university"),
            ("05010000", "students"),
        ],
    },
    MediaTopicGroup {
        code: "06000000",
        name: "Environment",
        topics: &[
            ("06001000", "climate change"),
            ("06002000", "conservation"),
            ("06005000", "pollution"),
            ("06006000", "nature"),
            ("06011000", "renewable energy"),
        ],
    },
    MediaTopicGroup {
        code: "07000000",
        name: "Health",
        topics: &[
            ("07001000", "healthcare"),
            ("07005000", "hospital"),
            ("07008000", "medical research"),
            ("07011000", "public health"),
        ],
    },
    MediaTopicGroup {
        code: "08000000",
        name: "Human Interest",
        topics: &[
            ("08001000", "portrait"),
            ("08003000", "ceremony"),
            ("08006000", "royalty"),
            ("08007000", "celebrity"),
        ],
    },
    MediaTopicGroup {
        code: "09000000",
        name: "Labour",
        topics: &[
            ("09002000", "employment"),
            ("09003000", "strike"),
            ("09004000", "trade union"),
        ],
    },
    MediaTopicGroup {
        code: "10000000",
        name: "Lifestyle & Leisure",
        topics: &[
            ("10004000", "food & drink"),
            ("10006000", "travel"),
            ("10010000", "fashion"),
            ("10012000", "outdoor"),
        ],
    },
    MediaTopicGroup {
        code: "11000000",
        name: "Politics",
        topics: &[
            ("11003000", "election"),
            ("11006000", "government"),
            ("11009000", "parliament"),
            ("11014000", "foreign policy"),
            ("11016000", "press conference"),
            ("11024000", "demonstration"),
        ],
    },
    MediaTopicGroup {
        code: "12000000",
        name: "Religion & Belief",
        topics: &[
            ("12004000", "church"),
            ("12009000", "religion"),
        ],
    },
    MediaTopicGroup {
        code: "13000000",
        name: "Science & Technology",
        topics: &[
            ("13004000", "technology"),
            ("13008000", "space"),
            ("13010000", "artificial intelligence"),
            ("13018000", "research"),
        ],
    },
    MediaTopicGroup {
        code: "14000000",
        name: "Society",
        topics: &[
            ("14006000", "family"),
            ("14010000", "immigration"),
            ("14015000", "social issues"),
            ("14024000", "community"),
        ],
    },
    MediaTopicGroup {
        code: "15000000",
        name: "Sport",
        topics: &[
            ("15054000", "football"),
            ("15052000", "skiing"),
            ("15005000", "athletics"),
            ("15029000", "handball"),
            ("15019000", "cycling"),
            ("15073000", "olympics"),
        ],
    },
    MediaTopicGroup {
        code: "16000000",
        name: "Conflict, War & Peace",
        topics: &[
            ("16001000", "defence"),
            ("16003000", "protest"),
            ("16009000", "peacekeeping"),
            ("16011000", "military"),
        ],
    },
    MediaTopicGroup {
        code: "17000000",
        name: "Weather",
        topics: &[
            ("17001000", "storm"),
            ("17002000", "snow"),
            ("17004000", "weather"),
        ],
    },
];

/// Toggle a structured keyword leaf on `meta` (returns `true` if added, `false` if removed).
pub fn toggle_structured_keyword(
    meta: &mut PhotoMetadata,
    category: &str,
    tag: &str,
    include_parent: bool,
) -> bool {
    if let Some(pos) = meta
        .keywords
        .iter()
        .position(|k| k.eq_ignore_ascii_case(tag.trim()))
    {
        meta.keywords.remove(pos);
        meta.has_saved_metadata = meta.has_descriptive_content();
        false
    } else {
        apply_structured_keyword(meta, category, tag, include_parent);
        true
    }
}

/// Apply a structured keyword leaf (plus its parent category if `include_parent` is true).
pub fn apply_structured_keyword(
    meta: &mut PhotoMetadata,
    category: &str,
    tag: &str,
    include_parent: bool,
) {
    if include_parent && !category.trim().is_empty() {
        meta.add_keyword(&category.to_lowercase());
    }
    meta.add_keyword(tag);
    meta.has_saved_metadata = true;
}

/// Apply or toggle an IPTC Media Topic (adds/removes both keyword label and official NewsCodes `subject_code`).
pub fn toggle_media_topic(meta: &mut PhotoMetadata, code: &str, label: &str) -> bool {
    if let Some(pos) = meta
        .keywords
        .iter()
        .position(|k| k.eq_ignore_ascii_case(label))
    {
        meta.keywords.remove(pos);
        meta.subject_code.retain(|c| c != code);
        meta.has_saved_metadata = meta.has_descriptive_content();
        false
    } else {
        meta.add_keyword(label);
        if !meta.subject_code.iter().any(|c| c == code) {
            meta.subject_code.push(code.to_string());
        }
        meta.has_saved_metadata = true;
        true
    }
}

/// Editable IPTC Metadata field identifier for customizable ordering & requirement severity:
/// SwiftUI's `MetadataFieldID.userSelectable` (every field but Digital Source Type, which has its
/// own vocabulary editor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MetadataFieldId {
    Headline,
    Description,
    ExtendedDescription,
    Keywords,
    PersonShown,
    OrganisationShownName,
    OrganisationShownCode,
    Urgency,
    SceneCode,
    SubjectCode,
    MediaTopic,
    Genre,
    Creator,
    CreatorJobTitle,
    DescriptionWriter,
    Credit,
    Copyright,
    RightsUsageTerms,
    WebStatementOfRights,
    DigitalImageGuid,
    ImageSupplierImageId,
    ImageSupplier,
    JobId,
    DateCreated,
    City,
    Sublocation,
    ProvinceState,
    Country,
    CountryCode,
    Event,
    Instructions,
    Source,
}

impl MetadataFieldId {
    /// SwiftUI `MetadataFieldID.userSelectable`, in declaration order: Metadata Review's cells,
    /// required-field settings and the Missing Field filter.
    pub const USER_SELECTABLE: [Self; 32] = [
        Self::Headline,
        Self::Description,
        Self::ExtendedDescription,
        Self::Keywords,
        Self::PersonShown,
        Self::OrganisationShownName,
        Self::OrganisationShownCode,
        Self::Urgency,
        Self::SceneCode,
        Self::SubjectCode,
        Self::MediaTopic,
        Self::Genre,
        Self::Creator,
        Self::CreatorJobTitle,
        Self::DescriptionWriter,
        Self::Credit,
        Self::Copyright,
        Self::RightsUsageTerms,
        Self::WebStatementOfRights,
        Self::DigitalImageGuid,
        Self::ImageSupplierImageId,
        Self::ImageSupplier,
        Self::JobId,
        Self::DateCreated,
        Self::City,
        Self::Sublocation,
        Self::ProvinceState,
        Self::Country,
        Self::CountryCode,
        Self::Event,
        Self::Instructions,
        Self::Source,
    ];

    /// SwiftUI `MetadataFieldID.editorFields` (primary, then additional editors): the default
    /// `iptcMetadataFieldOrder`.
    pub const DEFAULT_ORDER: [Self; 32] = [
        Self::Headline,
        Self::Description,
        Self::ExtendedDescription,
        Self::Keywords,
        Self::PersonShown,
        Self::OrganisationShownName,
        Self::OrganisationShownCode,
        Self::Copyright,
        Self::Creator,
        Self::RightsUsageTerms,
        Self::WebStatementOfRights,
        Self::DigitalImageGuid,
        Self::ImageSupplierImageId,
        Self::ImageSupplier,
        Self::JobId,
        Self::DateCreated,
        Self::Urgency,
        Self::SceneCode,
        Self::SubjectCode,
        Self::MediaTopic,
        Self::Genre,
        Self::CreatorJobTitle,
        Self::DescriptionWriter,
        Self::Credit,
        Self::Source,
        Self::City,
        Self::Sublocation,
        Self::ProvinceState,
        Self::Country,
        Self::CountryCode,
        Self::Event,
        Self::Instructions,
    ];

    /// A stored order with duplicates dropped and fields it lacks (added since it was saved)
    /// appended in the default order (SwiftUI `resolvedEditorFieldOrder`).
    pub fn normalized_order(stored: &[Self]) -> Vec<Self> {
        let mut order: Vec<Self> = Vec::new();
        for field in stored.iter().chain(Self::DEFAULT_ORDER.iter()) {
            if !order.contains(field) {
                order.push(*field);
            }
        }
        order
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Headline => "Headline",
            Self::Description => "Description",
            Self::ExtendedDescription => "Extended Description",
            Self::Keywords => "Keywords",
            Self::PersonShown => "Person Shown",
            Self::OrganisationShownName => "Organisation Shown Name",
            Self::OrganisationShownCode => "Organisation Shown Code",
            Self::Urgency => "Urgency",
            Self::SceneCode => "Scene Code",
            Self::SubjectCode => "Subject Code",
            Self::MediaTopic => "Media Topic",
            Self::Genre => "Genre",
            Self::Creator => "Creator",
            Self::CreatorJobTitle => "Creator Job Title",
            Self::DescriptionWriter => "Description Writer",
            Self::Credit => "Credit",
            Self::Copyright => "Copyright",
            Self::RightsUsageTerms => "Rights Usage Terms",
            Self::WebStatementOfRights => "Web Statement of Rights",
            Self::DigitalImageGuid => "Digital Image GUID",
            Self::ImageSupplierImageId => "Image Supplier Image ID",
            Self::ImageSupplier => "Image Supplier",
            Self::JobId => "Job ID",
            Self::DateCreated => "Date Created",
            Self::City => "City",
            Self::Sublocation => "Sublocation",
            Self::ProvinceState => "State / Province",
            Self::Country => "Country",
            Self::CountryCode => "Country Code",
            Self::Event => "Event",
            Self::Instructions => "Instructions",
            Self::Source => "Source",
        }
    }

    /// [`display_name`](Self::display_name) translated for the UI.
    pub fn localized_name(self) -> &'static str {
        crate::metadata::localized_field_name(self.display_name())
    }

    pub fn move_before(order: &[Self], field: Self, target: Self) -> Vec<Self> {
        if field == target {
            return order.to_vec();
        }
        let Some(src) = order.iter().position(|&f| f == field) else {
            return order.to_vec();
        };
        if !order.contains(&target) {
            return order.to_vec();
        }
        let mut result = order.to_vec();
        result.remove(src);
        if let Some(dst) = result.iter().position(|&f| f == target) {
            result.insert(dst, field);
        }
        result
    }

    /// Move `field` immediately after `target` (including after the last row).
    pub fn move_after(order: &[Self], field: Self, target: Self) -> Vec<Self> {
        if field == target {
            return order.to_vec();
        }
        let Some(src) = order.iter().position(|&f| f == field) else {
            return order.to_vec();
        };
        if !order.contains(&target) {
            return order.to_vec();
        }
        let mut result = order.to_vec();
        result.remove(src);
        if let Some(dst) = result.iter().position(|&f| f == target) {
            result.insert(dst + 1, field);
        }
        result
    }

    pub fn is_missing_in(self, meta: &PhotoMetadata) -> bool {
        let blank = |s: &str| s.trim().is_empty();
        match self {
            Self::Headline => blank(&meta.headline),
            Self::Description => blank(&meta.description),
            Self::ExtendedDescription => blank(&meta.extended_description),
            Self::Keywords => meta.keywords.is_empty(),
            Self::PersonShown => meta.person_shown.is_empty(),
            Self::OrganisationShownName => meta.organisation_in_image.is_empty(),
            Self::OrganisationShownCode => meta.organisation_in_image_code.is_empty(),
            Self::Urgency => meta.urgency.is_none(),
            Self::SceneCode => meta.scene.is_empty(),
            Self::SubjectCode => meta.subject_code.is_empty(),
            Self::MediaTopic => meta.media_topics.is_empty(),
            Self::Genre => meta.genres.is_empty(),
            Self::Creator => meta.creators.iter().all(|c| blank(c)),
            Self::CreatorJobTitle => blank(&meta.creator_job_title),
            Self::DescriptionWriter => blank(&meta.caption_writer),
            Self::Credit => blank(&meta.credit),
            Self::Copyright => blank(&meta.copyright),
            Self::RightsUsageTerms => blank(&meta.rights_usage_terms),
            Self::WebStatementOfRights => blank(&meta.web_statement),
            Self::DigitalImageGuid => blank(&meta.digital_image_guid),
            Self::ImageSupplierImageId => blank(&meta.image_supplier_image_id),
            Self::ImageSupplier => meta.image_suppliers.iter().all(|s| s.is_empty()),
            Self::JobId => blank(&meta.job_id),
            Self::DateCreated => meta.date_created.as_deref().is_none_or(blank),
            Self::City => blank(&meta.location_created.city),
            Self::Sublocation => blank(&meta.location_created.sublocation),
            Self::ProvinceState => blank(&meta.location_created.state),
            Self::Country => blank(&meta.location_created.country),
            Self::CountryCode => blank(&meta.location_created.country_code),
            Self::Event => blank(&meta.event),
            Self::Instructions => blank(&meta.instructions),
            Self::Source => blank(&meta.source),
        }
    }
}

/// Evaluate missing/under-length required metadata fields honoring the user's configured
/// `metadata_field_requirements`, `headline_min_len`, and `description_min_len` from Settings.
/// When no custom requirements are configured, falls back to the 4 core editorial fields
/// (`Headline`, `Description`, `Creator`, `Copyright`) plus any configured min lengths.
pub fn evaluate_configured_required_fields(
    meta: &PhotoMetadata,
    requirements: &BTreeMap<String, MetadataRequirementLevel>,
    headline_min_len: usize,
    description_min_len: usize,
) -> Vec<&'static str> {
    let mut issues = Vec::new();
    let has_custom_required = requirements
        .values()
        .any(|&lvl| lvl == MetadataRequirementLevel::Required);

    if has_custom_required {
        for field in MetadataFieldId::DEFAULT_ORDER {
            let key = format!("{field:?}");
            if requirements.get(&key) == Some(&MetadataRequirementLevel::Required)
                && field.is_missing_in(meta)
            {
                issues.push(field.display_name());
            }
        }
    } else {
        for field in [
            MetadataFieldId::Headline,
            MetadataFieldId::Description,
            MetadataFieldId::Creator,
            MetadataFieldId::Copyright,
        ] {
            if field.is_missing_in(meta) {
                issues.push(field.display_name());
            }
        }
    }

    // SwiftUI checks a minimum length only for a field set to Warn or Require.
    let checked = |field: MetadataFieldId| {
        if has_custom_required {
            requirements.get(&format!("{field:?}")).is_some_and(|&l| l != MetadataRequirementLevel::Optional)
        } else {
            true
        }
    };
    if headline_min_len > 0
        && checked(MetadataFieldId::Headline)
        && !meta.headline.trim().is_empty()
        && meta.headline.trim().chars().count() < headline_min_len
        && !issues.contains(&"Headline")
    {
        issues.push("Headline (too short)");
    }
    if description_min_len > 0
        && checked(MetadataFieldId::Description)
        && !meta.description.trim().is_empty()
        && meta.description.trim().chars().count() < description_min_len
        && !issues.contains(&"Description")
    {
        issues.push("Description (too short)");
    }
    issues
}

/// Expand Photo Mechanic-style delimited Code Replacements (default `\code\`) using `codes`.
/// Unknown codes are left untouched so normal backslash sequences or team codes aren't damaged.
pub fn expand_code_replacements(
    text: &str,
    codes: &BTreeMap<String, String>,
    delimiter: &str,
) -> String {
    if codes.is_empty() || delimiter.is_empty() || !text.contains(delimiter) {
        return text.to_string();
    }
    let dlen = delimiter.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < text.len() {
        if text[i..].starts_with(delimiter) {
            let start = i + dlen;
            if let Some(rel_end) = text[start..].find(delimiter) {
                let code = &text[start..start + rel_end];
                if !code.is_empty() && !code.contains('\n') && code.len() <= 64 {
                    let matched = codes.get(code).or_else(|| {
                        let lower = code.to_ascii_lowercase();
                        codes
                            .iter()
                            .find(|(k, _)| k.to_ascii_lowercase() == lower)
                            .map(|(_, v)| v)
                    });
                    if let Some(replacement) = matched {
                        out.push_str(replacement);
                        i = start + rel_end + dlen;
                        continue;
                    }
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn code_replacements_path() -> PathBuf {
    app_config_dir().join("code_replacements.json")
}

pub fn load_code_replacements() -> BTreeMap<String, String> {
    std::fs::read(code_replacements_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_code_replacements(codes: &BTreeMap<String, String>) {
    let path = code_replacements_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(codes) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MetadataRequirementLevel {
    #[default]
    Optional,
    Recommended,
    Required,
}

impl MetadataRequirementLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Optional => "Optional",
            Self::Recommended => "Recommended",
            Self::Required => "Required",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Optional => Self::Recommended,
            Self::Recommended => Self::Required,
            Self::Required => Self::Optional,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ApprovedKeywordsMode {
    #[default]
    Off,
    Suggest,
    Warn,
    Strict,
}

impl ApprovedKeywordsMode {
    pub const ALL: [Self; 4] = [Self::Off, Self::Suggest, Self::Warn, Self::Strict];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Suggest => "Suggest",
            Self::Warn => "Warn",
            Self::Strict => "Strict",
        }
    }
}

/// Normalize Planning visible day-span choice (valid: 3, 5, 7; default: 5).
pub fn normalize_planning_visible_days(days: usize) -> usize {
    match days {
        3 | 5 | 7 => days,
        _ => 5,
    }
}

/// Persistent workspace & browser display preferences stored in `app_config_dir()/settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorkspaceSettings {
    pub last_dir: Option<PathBuf>,
    pub thumb_card_width: f32,
    pub thumb_fill: bool,
    pub show_filename: bool,
    pub show_format_badge: bool,
    pub browser_always_show_subfolders: bool,
    /// Tint thumbnail card borders with each photo's color label (PR #151).
    pub thumb_color_border: bool,
    /// Show compact `★N` badge instead of 5-star strip on thumbnails (PR #151).
    pub thumb_compact_stars: bool,
    /// Optional aspect-preserving proportional-rows grid layout in Organize (PR #151).
    pub browser_proportional_rows: bool,
    /// Collapsible Technical Metadata sidebar disclosure state (PR #147).
    pub technical_metadata_expanded: bool,
    /// Collapsible Luminance Range disclosure state in Develop mask inspector (PR #156).
    pub luminance_range_expanded: bool,
    /// Last edited/reviewed photo path safely pre-selected in Organize on startup (PR #155).
    pub last_selected_photo_path: Option<PathBuf>,
    /// Expand metadata template variables automatically on ingest/import (PR #147).
    pub process_variables_on_import: bool,
    /// Expand metadata variables before upload by default (PR #150).
    pub process_variables_before_upload: bool,
    pub show_sidebar: bool,
    pub show_inspector: bool,
    pub show_face_bar: bool,
    pub show_sidebar_scopes: bool,
    pub auto_advance: bool,
    pub pair_raw_jpeg: bool,
    pub auto_save_metadata: bool,
    pub sort_field: String,
    pub sort_ascending: bool,
    // Extended SwiftUI-style Settings preferences
    pub reopen_last_folder: bool,
    pub include_parent_keywords: bool,
    pub include_keyword_synonyms: bool,
    pub face_similarity_threshold: f32,
    pub auto_match_known_people: bool,
    pub show_face_boxes_in_loupe: bool,
    pub face_tiled_detection: bool,
    /// The user removed (or cancelled) the neural face models, so launch must not auto-download
    /// them again until they download manually (SwiftUI `auraFaceUserRemoved`, PR #170).
    pub face_models_user_removed: bool,
    pub default_creator: String,
    pub default_copyright: String,
    pub default_credit: String,
    pub default_source: String,
    pub default_rights_usage_terms: String,
    pub default_caption_writer: String,
    pub default_digital_source_type: DigitalSourceType,
    /// The names written to `xmp:Label` (Photo Mechanic's colour names, or Bridge's).
    pub xmp_label_naming: crate::metadata::XmpLabelNaming,
    // Persistent browser tab session
    pub open_tabs: Vec<PathBuf>,
    pub active_tab_index: usize,
    /// The full tab/split layout as SwiftUI's `browserPaneSession.v1` JSON
    /// (see `crate::browser_pane_session`). `open_tabs` is its flattened reading order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_pane_session: Option<serde_json::Value>,
    // Configurable visible Metadata Inspector groups
    pub show_inspector_editorial_extra: bool,
    pub show_inspector_contact: bool,
    pub show_inspector_loc_created: bool,
    pub show_inspector_loc_shown: bool,
    // Develop sidebar collapsible & reorderable multi-scope state (3.0.0-beta.10)
    pub develop_expanded_scopes: String,
    pub develop_scope_order: String,
    // Global Develop inspector section order & hidden optional controls (Settings → Develop →
    // Sliders). Raw SwiftUI identifiers kept as strings so unknown or future values never fail
    // the whole settings file; decoded via `DevelopControlsLayout::from_stored`.
    pub develop_section_order: Vec<String>,
    pub hidden_develop_sliders: Vec<String>,
    // Analysis inspector collapsible & reorderable multi-scope state (all 4 expanded by default)
    pub analysis_expanded_scopes: String,
    pub analysis_scope_order: String,
    // Last opened primary workspace tab ("Planning", "Organize", "Develop", "Review", "Deliver", "Analysis")
    pub last_primary_workspace_tab: String,
    // Planning timeline visible day count (3, 5, or 7; defaults to 5)
    pub planning_visible_days: usize,
    // Structured Person Shown option: also add category names as Keywords
    pub structured_person_shown_categories_as_keywords: bool,
    // Customizable IPTC Metadata Fields order, requirement levels, and min lengths
    pub metadata_field_order: Vec<MetadataFieldId>,
    pub metadata_field_requirements: BTreeMap<String, MetadataRequirementLevel>,
    pub headline_min_len: usize,
    pub description_min_len: usize,
    /// `metadataMinimumLengths` for fields other than Headline and Description (keyed like
    /// `metadata_field_requirements`); SwiftUI's Settings only edit those two, but synced
    /// values for the rest still validate.
    #[serde(default)]
    pub metadata_minimum_lengths: BTreeMap<String, usize>,
    // Approved Keywords controlled vocabulary
    pub approved_keywords_mode: ApprovedKeywordsMode,
    pub approved_keywords: Vec<String>,
    // Default RAW decode profile ("Camera" or "Linear") when per-image override is None
    pub default_raw_decode_profile: crate::edits::RawDecodeProfile,
    // Last seen What's New release version string
    pub whats_new_seen_version: String,
    // Local Whisper transcription preferences
    pub whisper_ffmpeg_path: String,
    pub whisper_model_path: String,
    pub whisper_language: String,
    pub whisper_auto_associate_wav: bool,
    // Photographer initials for `{initials}` variable (Settings -> Metadata -> Variables)
    pub user_initials: String,
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            last_dir: None,
            thumb_card_width: 204.0,
            thumb_fill: false,
            show_filename: true,
            show_format_badge: false,
            browser_always_show_subfolders: false,
            thumb_color_border: false,
            thumb_compact_stars: false,
            browser_proportional_rows: false,
            technical_metadata_expanded: true,
            luminance_range_expanded: false,
            last_selected_photo_path: None,
            process_variables_on_import: true,
            process_variables_before_upload: true,
            show_sidebar: true,
            show_inspector: true,
            show_face_bar: true,
            show_sidebar_scopes: false,
            auto_advance: false,
            pair_raw_jpeg: false,
            auto_save_metadata: true,
            sort_field: "name".to_string(),
            sort_ascending: true,
            reopen_last_folder: true,
            include_parent_keywords: true,
            include_keyword_synonyms: false,
            face_similarity_threshold: 0.80,
            auto_match_known_people: true,
            show_face_boxes_in_loupe: false,
            face_tiled_detection: false,
            face_models_user_removed: false,
            default_creator: String::new(),
            default_copyright: String::new(),
            default_credit: String::new(),
            default_source: String::new(),
            default_rights_usage_terms: String::new(),
            default_caption_writer: String::new(),
            default_digital_source_type: DigitalSourceType::DigitalCapture,
            xmp_label_naming: crate::metadata::XmpLabelNaming::PhotoMechanic,
            open_tabs: Vec::new(),
            active_tab_index: 0,
            browser_pane_session: None,
            show_inspector_editorial_extra: true,
            show_inspector_contact: true,
            show_inspector_loc_created: true,
            show_inspector_loc_shown: true,
            develop_expanded_scopes: "waveform,vectorscope".to_string(),
            develop_scope_order: "waveform,vectorscope,parade,chromaticity".to_string(),
            develop_section_order: crate::develop_controls::DevelopControlsLayout::default()
                .stored_order(),
            hidden_develop_sliders: Vec::new(),
            analysis_expanded_scopes: "waveform,vectorscope,parade,chromaticity".to_string(),
            analysis_scope_order: "waveform,vectorscope,parade,chromaticity".to_string(),
            last_primary_workspace_tab: "Organize".to_string(),
            planning_visible_days: 5,
            structured_person_shown_categories_as_keywords: false,
            metadata_field_order: MetadataFieldId::DEFAULT_ORDER.to_vec(),
            metadata_field_requirements: BTreeMap::new(),
            // SwiftUI `MetadataRequirements.defaultMinimumLengths`.
            headline_min_len: 10,
            description_min_len: 30,
            metadata_minimum_lengths: BTreeMap::new(),
            approved_keywords_mode: ApprovedKeywordsMode::Off,
            approved_keywords: Vec::new(),
            default_raw_decode_profile: crate::edits::RawDecodeProfile::Camera,
            whats_new_seen_version: String::new(),
            whisper_ffmpeg_path: "ffmpeg".to_string(),
            whisper_model_path: String::new(),
            whisper_language: "auto".to_string(),
            whisper_auto_associate_wav: true,
            user_initials: String::new(),
        }
    }
}

/// Loads `settings.json`, then overlays the fields shared with SwiftUI's preferences
/// (see [`crate::swift_settings`]).
pub fn load_workspace_settings() -> WorkspaceSettings {
    let mut settings = read_workspace_settings_file().unwrap_or_default();
    crate::swift_settings::apply_to_workspace(&mut settings);
    crate::metadata::set_xmp_label_naming(settings.xmp_label_naming);
    settings
}

fn read_workspace_settings_file() -> Option<WorkspaceSettings> {
    let text = std::fs::read_to_string(app_config_dir().join("settings.json")).ok()?;
    serde_json::from_str::<WorkspaceSettings>(&text).ok()
}

/// Saves `settings.json` and writes the shared fields the user changed to SwiftUI's
/// preferences.
pub fn save_workspace_settings(settings: &WorkspaceSettings) {
    crate::metadata::set_xmp_label_naming(settings.xmp_label_naming);
    crate::swift_settings::write_from_workspace(settings, read_workspace_settings_file());
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    // Saved on every folder change; skip the write when nothing changed.
    let path = dir.join("settings.json");
    if let Ok(json) = serde_json::to_string_pretty(settings)
        && std::fs::read(&path).ok().as_deref() != Some(json.as_bytes())
    {
        let _ = std::fs::write(path, json);
    }
}

/// Reusable Develop Preset / Template (matching SwiftUI `DevelopTemplate`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DevelopTemplate {
    pub id: String,
    pub name: String,
    pub settings: crate::edits::EditSettings,
    pub include_crop: bool,
    pub shortcut_slot: Option<u8>,
}

impl Default for DevelopTemplate {
    fn default() -> Self {
        Self {
            id: crate::swift_codable::new_uuid(),
            name: "New Develop Preset".to_string(),
            settings: crate::edits::EditSettings::default(),
            include_crop: false,
            shortcut_slot: None,
        }
    }
}

impl DevelopTemplate {
    /// Apply this develop template onto `target`, preserving per-photo redactions, versions, and optionally crop/geometry.
    pub fn apply_to(&self, target: &mut crate::edits::EditSettings) {
        let keep_crop = target.crop;
        let keep_rot = target.rotation_quarter_turns;
        let keep_straighten = target.straighten_degrees;
        let keep_flip_h = target.flip_horizontal;
        let keep_flip_v = target.flip_vertical;
        let keep_redactions = target.redactions.clone();
        let keep_anonymizer = target.anonymizer.clone();
        let keep_versions = target.versions.clone();
        let keep_default_version_id = target.default_version_id;
        let keep_anon_layers: Vec<_> = target
            .layers
            .iter()
            .filter(|l| l.is_active_anonymizer())
            .map(|l| {
                let mut m = l.clone();
                m.materialize_from_source(&target.layers);
                m
            })
            .collect();

        *target = self.settings.clone();
        target.redactions = keep_redactions;
        target.anonymizer = crate::anonymizer::AnonymizerSettings::at_least_as_strong(
            keep_anonymizer.as_ref(),
            self.settings.anonymizer.as_ref(),
        );
        target.versions = keep_versions;
        target.default_version_id = keep_default_version_id;
        if !keep_anon_layers.is_empty() {
            let mut next_id = crate::layer_id::LayerId::new();
            for mut al in keep_anon_layers {
                if !target.layers.iter().any(|l| {
                    l.is_active_anonymizer()
                        && l.kind == al.kind
                        && (l.cx - al.cx).abs() < 1e-3
                        && (l.cy - al.cy).abs() < 1e-3
                        && l.dabs.len() == al.dabs.len()
                }) {
                    if target.layers.iter().any(|l| l.id == al.id) {
                        al.id = next_id;
                        next_id = crate::layer_id::LayerId::new();
                    }
                    target.layers.push(al);
                }
            }
        }
        if !self.include_crop {
            target.crop = keep_crop;
            target.rotation_quarter_turns = keep_rot;
            target.straighten_degrees = keep_straighten;
            target.flip_horizontal = keep_flip_h;
            target.flip_vertical = keep_flip_v;
        }
    }
}

/// Develop templates from the library shared with SwiftUI (`Templates/Develop/<UUID>.json`).
/// The old `develop_templates.json` is imported into it once.
pub fn load_develop_templates() -> Vec<DevelopTemplate> {
    crate::swift_templates::develop_library().load()
}

pub fn save_develop_templates(templates: &[DevelopTemplate]) {
    if let Err(err) = crate::swift_templates::develop_library().save(templates) {
        eprintln!("Could not save Develop templates: {err:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Variable labels and categories are translated at display time with `tr()`,
    /// which the `tr!` literal scan can't see, so every one needs a catalog row.
    #[test]
    fn variable_catalog_labels_are_translated() {
        let tables = [
            include_str!(concat!(env!("OUT_DIR"), "/l10n_nb.json")),
            include_str!(concat!(env!("OUT_DIR"), "/l10n_de.json")),
            include_str!(concat!(env!("OUT_DIR"), "/l10n_fr.json")),
            include_str!(concat!(env!("OUT_DIR"), "/l10n_es.json")),
            include_str!(concat!(env!("OUT_DIR"), "/l10n_zh-Hans.json")),
        ]
        .map(|json| serde_json::from_str::<std::collections::HashMap<String, String>>(json).unwrap());
        let missing: Vec<&str> = VARIABLE_CATALOG
            .iter()
            .flat_map(|doc| [doc.label, doc.category])
            .filter(|key| tables.iter().any(|t| !t.contains_key(*key)))
            .collect();
        assert!(missing.is_empty(), "untranslated variable labels: {missing:?}");
    }

    #[test]
    fn stored_field_orders_gain_new_fields_in_swiftui_order() {
        let order = MetadataFieldId::normalized_order(&[
            MetadataFieldId::Keywords,
            MetadataFieldId::Headline,
            MetadataFieldId::Keywords,
        ]);
        assert_eq!(order.len(), 32);
        assert_eq!(&order[..4], &[
            MetadataFieldId::Keywords,
            MetadataFieldId::Headline,
            MetadataFieldId::Description,
            MetadataFieldId::ExtendedDescription,
        ]);
        let mut meta = PhotoMetadata::default();
        assert!(MetadataFieldId::ProvinceState.is_missing_in(&meta));
        meta.location_created.state = "Oslo".into();
        assert!(!MetadataFieldId::ProvinceState.is_missing_in(&meta));
    }

    #[test]
    fn workspace_settings_roundtrip_and_defaults() {
        let s = WorkspaceSettings {
            last_dir: Some(PathBuf::from("/photos/2026-06-19")),
            thumb_card_width: 260.0,
            thumb_fill: true,
            show_filename: false,
            show_format_badge: true,
            show_sidebar: false,
            show_inspector: true,
            show_face_bar: false,
            show_sidebar_scopes: true,
            auto_advance: true,
            pair_raw_jpeg: true,
            auto_save_metadata: false,
            sort_field: "date".to_string(),
            sort_ascending: false,
            ..WorkspaceSettings::default()
        };
        let json = serde_json::to_string_pretty(&s).unwrap();
        let parsed: WorkspaceSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, s);

        // Partial JSON fills remaining fields with defaults
        let partial: WorkspaceSettings = serde_json::from_str(r#"{"thumb_fill": true}"#).unwrap();
        assert!(partial.thumb_fill);
        assert!(partial.show_sidebar);
        assert_eq!(partial.sort_field, "name");
    }

    #[test]
    fn variable_expansion_handles_dates_people_camera_and_custom() {
        let mut meta = PhotoMetadata {
            date_created: Some("2026-06-19 14:25:00".to_string()),
            person_shown: vec!["Anna Berg".to_string(), "Jonathan Holm".to_string()],
            creators: vec!["Truls Aagedal".to_string()],
            ..Default::default()
        };
        meta.location_created.city = "Oslo".to_string();

        let tech = TechnicalMeta {
            camera: Some("Canon EOS R1".to_string()),
            focal_length: Some("46 mm".to_string()),
            iso: Some(400),
            ..Default::default()
        };
        let mut custom = BTreeMap::new();
        custom.insert("event".to_string(), "Vixen Awards".to_string());

        let ctx = VariableContext {
            photo_path: Path::new("/tmp/TestImages/Vixen_01.jpg"),
            metadata: &meta,
            technical: &tech,
            custom_vars: &custom,
            sequence_index: 7,
        };

        let out = resolve_variables(
            "{dateCaptured:YYYY-MM-DD} {city} ({event}) #{seq:3}: {personsLeftToRight} [{camera} {focalLength}]",
            &ctx,
        );
        assert_eq!(
            out,
            "2026-06-19 Oslo (Vixen Awards) #007: From left: Anna Berg and Jonathan Holm [Canon EOS R1 46 mm]"
        );
    }

    #[test]
    fn template_application_resolves_and_appends_keywords() {
        let mut target = PhotoMetadata {
            keywords: vec!["existing".to_string()],
            person_shown: vec!["Jonathan".to_string()],
            creators: vec!["Truls Aagedal".to_string()],
            date_created: Some("2026-06-19".to_string()),
            ..Default::default()
        };
        target.location_created.city = "Oslo".to_string();

        let tpl = default_templates()[0].clone();
        let mut custom = BTreeMap::new();
        custom.insert("agency".to_string(), "TV 2".to_string());
        custom.insert("event".to_string(), "Pressekonferanse".to_string());

        tpl.apply_to(
            &mut target,
            Path::new("/photos/IMG_001.CR3"),
            &TechnicalMeta::default(),
            &custom,
            1,
        );

        assert_eq!(target.headline, "Pressekonferanse");
        assert_eq!(
            target.description,
            "2026-06-19, Oslo: Jonathan. Photo: Truls Aagedal / TV 2"
        );
        assert_eq!(target.copyright, "© 2026 Truls Aagedal / TV 2");
        assert_eq!(target.keywords, vec!["existing", "editorial", "news"]);
        assert_eq!(target.digital_source_type, DigitalSourceType::DigitalCapture);
    }

    #[test]
    fn variable_fallback_media_topics_and_template_backup_work() {
        let mut meta = PhotoMetadata::default();
        let tech = TechnicalMeta {
            width: 6000,
            height: 4000,
            ..Default::default()
        };
        let custom = BTreeMap::new();
        let ctx = VariableContext {
            photo_path: Path::new("/shoots/oslo/IMG_001.CR3"),
            metadata: &meta,
            technical: &tech,
            custom_vars: &custom,
            sequence_index: 2,
        };
        assert_eq!(
            resolve_variables("{city|Unknown City} ({dimensions})", &ctx),
            "Unknown City (6000x4000)"
        );

        assert!(toggle_media_topic(&mut meta, "11009000", "parliament"));
        assert!(meta.keywords.contains(&"parliament".to_string()));
        assert!(meta.subject_code.contains(&"11009000".to_string()));
        assert!(!toggle_media_topic(&mut meta, "11009000", "parliament"));
        assert!(meta.keywords.is_empty());
        assert!(meta.subject_code.is_empty());
    }

    #[test]
    fn template_shortcut_assignment_is_unique_and_persists() {
        let mut tpls = default_templates();
        assert!(tpls.len() >= 2);

        assign_template_shortcut(&mut tpls, 0, Some(1));
        assign_template_shortcut(&mut tpls, 1, Some(2));
        assert_eq!(find_template_for_shortcut(&tpls, 1), Some(0));
        assert_eq!(find_template_for_shortcut(&tpls, 2), Some(1));

        // Reassigning slot 1 to template #1 clears it from template #0
        assign_template_shortcut(&mut tpls, 1, Some(1));
        assert_eq!(tpls[0].shortcut_slot, None);
        assert_eq!(tpls[1].shortcut_slot, Some(1));
        assert_eq!(find_template_for_shortcut(&tpls, 1), Some(1));
        assert_eq!(find_template_for_shortcut(&tpls, 2), None);

        // Clearing works and out-of-range slots are ignored
        assign_template_shortcut(&mut tpls, 1, Some(0));
        assert_eq!(tpls[1].shortcut_slot, None);
    }

    /// M16: white balance is one relative model (0/0 = as shot) for RAW and non-RAW photos, so
    /// a develop template carries the same correction either way and a reset returns to as shot.
    #[test]
    fn develop_template_white_balance_stays_relative_between_raw_and_jpeg() {
        use crate::edits::EditSettings;
        use crate::metadata::xmp::{parse_xmp, serialize_xmp};
        let wb = |e: &EditSettings| (e.temperature, e.tint);
        let template_from = |settings: &EditSettings| DevelopTemplate {
            id: "wb".into(),
            name: "WB".into(),
            settings: settings.clone(),
            include_crop: false,
            shortcut_slot: None,
        };

        // Saved from a RAW file (round-tripped through its XMP sidecar), applied to a JPEG.
        let mut raw_edit = EditSettings::default();
        raw_edit.temperature = 18.0;
        raw_edit.tint = -6.0;
        let raw_xmp = serialize_xmp(&PhotoMetadata::default(), Some(&raw_edit));
        assert!(raw_xmp.contains("crs:IncrementalTemperature=\"+18\""));
        let raw_saved = parse_xmp(&raw_xmp).edits.expect("edits in sidecar");
        assert_eq!(wb(&raw_saved), (18.0, -6.0));
        let mut jpeg = EditSettings::default();
        jpeg.temperature = -40.0;
        jpeg.tint = 25.0;
        template_from(&raw_saved).apply_to(&mut jpeg);
        assert_eq!(wb(&jpeg), (18.0, -6.0));

        // And the reverse: saved from that JPEG, applied to a RAW with its own correction.
        let mut raw = EditSettings::default();
        raw.temperature = 5.0;
        template_from(&jpeg).apply_to(&mut raw);
        assert_eq!(wb(&raw), (18.0, -6.0));

        // Re-applying is stable, and a reset template returns both to as shot.
        template_from(&jpeg).apply_to(&mut raw);
        assert_eq!(wb(&raw), (18.0, -6.0));
        let reset = template_from(&EditSettings::default());
        reset.apply_to(&mut raw);
        reset.apply_to(&mut jpeg);
        assert_eq!(wb(&raw), (0.0, 0.0));
        assert_eq!(wb(&jpeg), (0.0, 0.0));
    }

    #[test]
    fn develop_template_apply_respects_include_crop_and_preserves_versions() {
        let mut tpl_settings = crate::edits::EditSettings::default();
        tpl_settings.exposure = 0.75;
        tpl_settings.contrast = 20.0;
        tpl_settings.rotation_quarter_turns = 1;
        tpl_settings.crop = crate::edits::CropRect {
            x: 0.1,
            y: 0.1,
            w: 0.8,
            h: 0.8,
        };

        let tpl_no_crop = DevelopTemplate {
            id: "t1".into(),
            name: "Editorial Punch".into(),
            settings: tpl_settings.clone(),
            include_crop: false,
            shortcut_slot: None,
        };

        let mut target = crate::edits::EditSettings::default();
        target.rotation_quarter_turns = 3;
        target.crop = crate::edits::CropRect {
            x: 0.2,
            y: 0.0,
            w: 0.6,
            h: 1.0,
        };
        target.save_named_version("Keep Me".to_string());

        tpl_no_crop.apply_to(&mut target);
        assert!((target.exposure - 0.75).abs() < 1e-5);
        assert!((target.contrast - 20.0).abs() < 1e-5);
        // Crop & rotation preserved when include_crop = false, and named versions preserved
        assert_eq!(target.rotation_quarter_turns, 3);
        assert!((target.crop.x - 0.2).abs() < 1e-5);
        assert_eq!(target.versions.len(), 1);

        let mut tpl_with_crop = tpl_no_crop;
        tpl_with_crop.include_crop = true;
        tpl_with_crop.apply_to(&mut target);
        assert_eq!(target.rotation_quarter_turns, 1);
        assert!((target.crop.x - 0.1).abs() < 1e-5);
        assert_eq!(target.versions.len(), 1);
    }

    #[test]
    fn metadata_field_order_and_planning_visible_days_normalize_cleanly() {
        let order = MetadataFieldId::DEFAULT_ORDER;
        let last = *order.last().unwrap();
        let first = order[0];
        let after_last = MetadataFieldId::move_after(&order, first, last);
        assert_eq!(after_last.last().copied(), Some(first));
        let second = after_last[1];
        let moved_before = MetadataFieldId::move_before(&after_last, first, second);
        assert_eq!(moved_before[1], first);

        assert_eq!(normalize_planning_visible_days(3), 3);
        assert_eq!(normalize_planning_visible_days(5), 5);
        assert_eq!(normalize_planning_visible_days(7), 7);
        assert_eq!(normalize_planning_visible_days(4), 5);
        assert_eq!(normalize_planning_visible_days(0), 5);
    }

    #[test]
    fn voice_memo_transcript_variable_behavior_policy_and_atomic_batch_preflight() {
        let meta = PhotoMetadata {
            location_created: LocationInfo {
                city: "Oslo".into(),
                country: "Norway".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let tech = TechnicalMeta::default();
        let vars = BTreeMap::new();
        let p = PathBuf::from("/virtual/shot.jpg");
        let ctx = VariableContext {
            photo_path: &p,
            metadata: &meta,
            technical: &tech,
            custom_vars: &vars,
            sequence_index: 1,
        };

        // Default resolve leaves {voiceMemoTranscript} unresolved without context
        assert_eq!(
            resolve_variables("Oslo: {voiceMemoTranscript}", &ctx),
            "Oslo: {voiceMemoTranscript}"
        );
        // With replace_missing_voice_memo_with_empty = true, missing transcript clears cleanly
        assert_eq!(
            resolve_variables_with_voice_memo("Oslo: {voiceMemoTranscript}", &ctx, None, true),
            "Oslo: "
        );
        // With transcript text provided, inserts reviewed text
        assert_eq!(
            resolve_variables_with_voice_memo(
                "{country}, {city}: {voiceMemoTranscript}",
                &ctx,
                Some("Spoken field note"),
                true
            ),
            "Norway, Oslo: Spoken field note"
        );

        // Destination policy allows prose fields and rejects typed/repeatable fields
        let mut ok_meta = meta.clone();
        ok_meta.description = "{country}, {city}: {voiceMemoTranscript}".into();
        assert_eq!(
            VoiceMemoTranscriptPolicy::validate_destinations(&ok_meta),
            Ok(vec![MetadataFieldId::Description])
        );
        let mut bad_meta = meta.clone();
        bad_meta.keywords = vec!["{voiceMemoTranscript}".into()];
        assert_eq!(
            VoiceMemoTranscriptPolicy::validate_destinations(&bad_meta),
            Err(VoiceMemoTranscriptError::IncompatibleDestinations(vec![
                MetadataFieldId::Keywords
            ]))
        );

        // Batch with one transcribed photo and one without memo resolves both cleanly
        let with_memo = PathBuf::from("/virtual/with-memo.jpg");
        let no_memo = PathBuf::from("/virtual/no-memo.jpg");
        let items = [
            (with_memo.as_path(), &ok_meta),
            (no_memo.as_path(), &ok_meta),
        ];
        let preflight = preflight_voice_memo_batch(&items, |path| {
            if path == with_memo.as_path() {
                Ok(VoiceMemoTranscriptContext {
                    reviewed_text: "Spoken note".into(),
                    source_memo_filename: Some("with-memo.WAV".into()),
                    memo_byte_count: Some(20),
                    memo_sha256: None,
                    association_profile: Some("sony-test".into()),
                })
            } else {
                Err(VoiceMemoTranscriptError::Missing)
            }
        })
        .unwrap();
        let mut m0 = ok_meta.clone();
        let mut m1 = ok_meta.clone();
        resolve_metadata_in_place_with_voice_memo(
            &mut m0,
            &with_memo,
            &tech,
            &vars,
            1,
            preflight[0].as_ref().map(|c| c.reviewed_text.as_str()),
        )
        .unwrap();
        resolve_metadata_in_place_with_voice_memo(
            &mut m1,
            &no_memo,
            &tech,
            &vars,
            2,
            preflight[1].as_ref().map(|c| c.reviewed_text.as_str()),
        )
        .unwrap();
        assert_eq!(m0.description, "Norway, Oslo: Spoken note");
        assert_eq!(m1.description, "Norway, Oslo: ");

        // One SourceChanged photo refuses the ENTIRE batch before any write
        let refused = preflight_voice_memo_batch(&items, |path| {
            if path == with_memo.as_path() {
                Ok(VoiceMemoTranscriptContext {
                    reviewed_text: "Spoken note".into(),
                    source_memo_filename: None,
                    memo_byte_count: None,
                    memo_sha256: None,
                    association_profile: None,
                })
            } else {
                Err(VoiceMemoTranscriptError::SourceChanged)
            }
        });
        assert_eq!(refused, Err(VoiceMemoTranscriptError::SourceChanged));
    }

    #[test]
    fn voice_memo_transcript_is_read_from_the_swift_metadata_sidecar() {
        let folder = crate::metadata_sidecar::tests::temp_folder("vm-transcript");
        let photo = folder.join("DSC00123.ARW");
        let memo_bytes = b"RIFF-fake-wav-payload-2026";
        std::fs::write(folder.join("DSC00123.WAV"), memo_bytes).unwrap();
        let sha = crate::ingest::sha256_hex(&crate::ingest::sha256_bytes(memo_bytes));
        let sidecar = serde_json::json!({
            "schemaVersion": 1, "version": 1, "sourceFile": "DSC00123.ARW",
            "pendingChanges": false,
            "voiceMemoTranscript": {
                "schemaVersion": 1,
                "sourceImageFilename": "DSC00123.ARW",
                "sourceMemoFilename": "DSC00123.WAV",
                "memoByteCount": memo_bytes.len(),
                "memoSHA256": sha,
                "associationProfileIdentifier": "sony-dual-card-exact-capture-v1",
                "localeIdentifier": "nb_NO",
                "provider": "Apple Speech",
                "providerModel": "on-device",
                "generatedAt": "2026-10-04T18:15:59Z",
                "generatedText": "dette er bilde to",
                "reviewedText": "  Dette er bilde to.  "
            }
        });
        let path = crate::metadata_sidecar::sidecar_path(&photo).unwrap();
        std::fs::write(&path, serde_json::to_vec_pretty(&sidecar).unwrap()).unwrap();
        // A stale plain-text transcript must not win over SwiftUI's record.
        std::fs::write(folder.join(".photo_metadata/DSC00123.transcript.txt"), "old").unwrap();

        let loaded = load_voice_memo_transcript_for_photo(&photo).unwrap();
        assert_eq!(loaded.reviewed_text, "Dette er bilde to.");
        assert_eq!(loaded.association_profile.as_deref(), Some("sony-dual-card-exact-capture-v1"));

        std::fs::write(folder.join("DSC00123.WAV"), b"RIFF-changed-audio-bytes!!").unwrap();
        assert_eq!(
            load_voice_memo_transcript_for_photo(&photo),
            Err(VoiceMemoTranscriptError::SourceChanged)
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn voice_memo_sidecar_loader_reads_swift_json_and_detects_audio_tampering() {
        let dir = std::env::temp_dir().join(format!(
            "apa_vm_sidecar_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let meta_dir = dir.join(".photo_metadata");
        std::fs::create_dir_all(&meta_dir).unwrap();

        let photo = dir.join("DSC00123.ARW");
        let memo = dir.join("DSC00123.WAV");
        let memo_bytes = b"RIFF-fake-wav-payload-2026";
        std::fs::write(&photo, b"raw").unwrap();
        std::fs::write(&memo, memo_bytes).unwrap();
        let sha = crate::ingest::sha256_hex(&crate::ingest::sha256_bytes(memo_bytes));

        let sidecar_json = serde_json::json!({
            "voiceMemoTranscript": {
                "schemaVersion": 1,
                "sourceImageFilename": "DSC00123.ARW",
                "sourceMemoFilename": "DSC00123.WAV",
                "memoByteCount": memo_bytes.len(),
                "memoSHA256": sha,
                "associationProfileIdentifier": "sony-wav",
                "reviewedText": "Prime minister arrives at Stortinget"
            }
        });
        std::fs::write(
            meta_dir.join("DSC00123.ARW.metadata.json"),
            serde_json::to_string_pretty(&sidecar_json).unwrap(),
        )
        .unwrap();

        // Valid memo loads cleanly
        let loaded = load_voice_memo_transcript_for_photo(&photo).unwrap();
        assert_eq!(loaded.reviewed_text, "Prime minister arrives at Stortinget");

        // Modifying the WAV audio file triggers SourceChanged
        std::fs::write(&memo, b"RIFF-changed-audio-bytes!!").unwrap();
        assert_eq!(
            load_voice_memo_transcript_for_photo(&photo),
            Err(VoiceMemoTranscriptError::SourceChanged)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn variable_expansion_handles_utc_fractional_dates_gps_and_initials() {
        let mut meta = PhotoMetadata::default();
        meta.date_created = Some("2026-12-25T14:25:09.123456Z".to_string());
        meta.creators = vec!["Truls Aagedal".to_string()];
        meta.gps_latitude = Some(59.9139);
        meta.gps_longitude = Some(10.7522);
        meta.location_created.city = "Oslo".to_string();
        meta.location_created.country = "Norway".to_string();
        let tech = TechnicalMeta::default();
        let custom = BTreeMap::new();
        let ctx = VariableContext {
            metadata: &meta,
            technical: &tech,
            photo_path: Path::new("/tmp/DSC_0001.NEF"),
            custom_vars: &custom,
            sequence_index: 1,
        };
        assert_eq!(
            resolve_variables("{dateCaptured:YYYY-MM-DD HH:mm:ss}", &ctx),
            "2026-12-25 14:25:09"
        );
        assert_eq!(resolve_variables("{initials}", &ctx), "TA");
        assert_eq!(resolve_variables("{gps:city}, {gps:country}", &ctx), "Oslo, Norway");
        assert_eq!(resolve_variables("{field:city}", &ctx), "Oslo");
        assert!(resolve_variables("{gps:lat}", &ctx).starts_with("59.9139"));
    }

    #[test]
    fn configured_required_fields_and_code_replacements_work() {
        let mut meta = PhotoMetadata::default();
        meta.headline = "Hi".to_string();
        meta.description = "Short".to_string();
        meta.creators = vec!["Truls".to_string()];
        meta.copyright = "© 2026".to_string();

        // Default fallback + min-length enforcement
        let issues = evaluate_configured_required_fields(&meta, &BTreeMap::new(), 10, 20);
        assert_eq!(issues, vec!["Headline (too short)", "Description (too short)"]);

        // Custom requirement profile (City + Keywords required)
        let mut reqs = BTreeMap::new();
        reqs.insert("City".to_string(), MetadataRequirementLevel::Required);
        reqs.insert("Keywords".to_string(), MetadataRequirementLevel::Required);
        reqs.insert("Headline".to_string(), MetadataRequirementLevel::Optional);
        let custom_issues = evaluate_configured_required_fields(&meta, &reqs, 0, 0);
        assert_eq!(custom_issues, vec!["Keywords", "City"]);

        // Photo Mechanic `\code\` replacements (case-insensitive, preserves unknown codes)
        let mut codes = BTreeMap::new();
        codes.insert("haaland".to_string(), "Erling Braut Haaland".to_string());
        codes.insert("oslo".to_string(), "Oslo, Norway".to_string());
        assert_eq!(
            expand_code_replacements("\\HAALAND\\ scores in \\oslo\\ (\\unknown\\)", &codes, "\\"),
            "Erling Braut Haaland scores in Oslo, Norway (\\unknown\\)"
        );
    }

    #[test]
    fn template_apply_with_provenance_resolves_location_before_headline_and_honors_affixes() {
        let mut target = PhotoMetadata::default();
        target.person_shown = vec![
            "Jonas Gahr Støre".to_string(),
            "Jørgen Oksvold".to_string(),
        ];
        let mut tpl = MetadataTemplate::default();
        tpl.name = "Press".to_string();
        tpl.location_created.city = "Oslo".to_string();
        tpl.headline = "Briefing in {field:city}".to_string();
        tpl.description = "{field:city}{persons:titleFirst} ({initials})".to_string();
        tpl.keywords = vec!["{persons}".to_string()];

        let mut titles = HashMap::new();
        titles.insert(
            crate::structured_import::canonical_keyword_key("Jonas Gahr Støre"),
            "statsminister".to_string(),
        );
        let seps = VariableListSeparatorSettings {
            person_separator: ", ".to_string(),
            person_final_separator: " og ".to_string(),
            ..Default::default()
        };
        let affixes = vec![VariableAffixRule::new("{field:city}", "", ": ")];
        let tech = TechnicalMeta::default();
        let custom = BTreeMap::new();

        let prov = tpl.apply_to_with_provenance(
            &mut target,
            Path::new("/tmp/IMG_1.CR3"),
            &tech,
            &custom,
            1,
            "TA",
            None,
            &titles,
            &seps,
            &affixes,
            None,
        );

        // Headline sees freshly resolved location_created.city (PR #165)
        assert_eq!(target.headline, "Briefing in Oslo");
        // Description uses custom final separator " og ", person titles, conditional affix ": ", and user initials
        assert_eq!(
            target.description,
            "Oslo: statsminister Jonas Gahr Støre og Jørgen Oksvold (TA)"
        );
        // Comma-delimited list fields use default separator ", " (not " og ", PR #164)
        assert_eq!(
            target.keywords,
            vec!["Jonas Gahr Støre, Jørgen Oksvold".to_string()]
        );
        assert!(prov.has_any_live_spans());
        assert_eq!(prov.field_provenance("description").unwrap().spans.len(), 3);
    }
}
