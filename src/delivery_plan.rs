//! SwiftUI's frozen `DeliveryPlan` (Models/DeliveryPlan.swift, schema 2) and the checks of
//! `DeliveryPlanningService.validateFrozenPlan`.
//!
//! The plan is the immutable contract behind a staged deadline delivery: the exact profile,
//! preflight result, renderer and writer settings, destination, accepted warnings and, for every
//! image, the source revision, resolved metadata and output name. Both apps store it as
//! `plan.json` in a workflow directory (see `delivery_journal`), and SwiftUI's Activity view
//! re-validates every stored plan, so a plan this app writes must pass SwiftUI's checks byte for
//! byte: its fingerprints are SHA-256 digests of `JSONEncoder` output with
//! `[.sortedKeys, .withoutEscapingSlashes]` and `millisecondsSince1970` dates.
//!
//! Dates this app writes are whole seconds, so Swift's decode/re-encode round trip reproduces
//! the same digits and the same fingerprint.

#![allow(dead_code)] // Consumers land with the delivery workflow.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::swift_codable::{SwiftJsonFormat, file_url_from_path, path_from_file_url, to_swift_json};

pub const PLAN_SCHEMA: i64 = 2;
pub const MAX_PLAN_BYTES: usize = 64 * 1_048_576;
/// `DeadlineLiveResourceIdentifier` for the app's current export settings.
pub const LIVE_EXPORT_REFERENCE: &str = "photo-agent.export.current.v1";

/// `IPTCMetadataVerificationField.writableFields`: every case except `captureDate`, in order.
pub const WRITABLE_FIELDS: [&str; 41] = [
    "headline",
    "localizedTitles",
    "description",
    "extendedDescription",
    "keywords",
    "personShown",
    "organisationsShownNames",
    "organisationsShownCodes",
    "digitalSourceType",
    "urgency",
    "sceneCodes",
    "subjectCodes",
    "mediaTopics",
    "genres",
    "creator",
    "creatorJobTitle",
    "descriptionWriter",
    "credit",
    "copyright",
    "rightsUsageTerms",
    "webStatementOfRights",
    "digitalImageGUID",
    "imageSupplierImageID",
    "imageSuppliers",
    "jobId",
    "dateCreated",
    "city",
    "sublocation",
    "provinceState",
    "country",
    "countryCode",
    "event",
    "instructions",
    "source",
    "creatorContactInfo",
    "locationsCreated",
    "locationsShown",
    "latitude",
    "longitude",
    "rating",
    "label",
];

/// `IPTCMetadataVerifier.applicableFields`: Localized Titles is checked only when the expected
/// metadata has any.
pub fn applicable_fields(resolved_metadata: &Value) -> Vec<String> {
    let has_titles = resolved_metadata
        .get("localizedTitles")
        .is_some_and(|v| !v.is_null());
    WRITABLE_FIELDS
        .iter()
        .filter(|f| has_titles || **f != "localizedTitles")
        .map(|f| f.to_string())
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Hashing
// ---------------------------------------------------------------------------------------------

/// `[.sortedKeys, .withoutEscapingSlashes]`, the encoder behind every delivery fingerprint.
pub const FINGERPRINT_FORMAT: SwiftJsonFormat = SwiftJsonFormat {
    pretty: false,
    sorted_keys: true,
    escape_slashes: false,
};

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Lowercase SHA-256 of the Swift encoding of `value`.
pub fn fingerprint_value(value: &Value) -> String {
    sha256_hex(to_swift_json(value, FINGERPRINT_FORMAT).as_bytes())
}

/// SHA-256 and byte count of a file, streamed.
pub fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let mut file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        total += n as u64;
    }
    let hex = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((hex, total))
}

pub fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Milliseconds since 1970 for "now", truncated to whole seconds (see the module docs).
pub fn now_ms() -> f64 {
    (chrono::Utc::now().timestamp() * 1000) as f64
}

// ---------------------------------------------------------------------------------------------
// Source revisions
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileResourceIdentifier {
    pub representation: String,
    pub value: String,
}

/// `SourceImageRevision`: the exact bytes a plan was frozen against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRevision {
    #[serde(rename = "canonicalURL")]
    pub canonical_url: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file_resource_identifier: Option<FileResourceIdentifier>,
    pub filename_at_creation: String,
    pub byte_count: i64,
    /// Milliseconds since 1970.
    pub content_modification_date: f64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub pixel_width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub pixel_height: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exif_orientation: Option<i64>,
    pub sha256: String,
    pub hash_completed_at: f64,
}

/// `url.standardizedFileURL.resolvingSymlinksInPath()`. Foundation also drops a leading
/// `/private` when the shorter path names the same existing file (`/private/var` → `/var`).
pub fn canonical_path(path: &Path) -> Result<PathBuf> {
    let resolved = std::fs::canonicalize(path).with_context(|| format!("resolve {}", path.display()))?;
    if let Ok(rest) = resolved.strip_prefix("/private") {
        let short = Path::new("/").join(rest);
        if short.exists() {
            return Ok(short);
        }
    }
    Ok(resolved)
}

impl SourceRevision {
    /// `SourceImageRevision.capture`: stat, hash, and stat again so a write during hashing is
    /// caught.
    pub fn capture(
        path: &Path,
        pixel_size: Option<(u32, u32)>,
        exif_orientation: Option<u16>,
    ) -> Result<Self> {
        let canonical = canonical_path(path)?;
        let stamp = |p: &Path| -> Result<(u64, i64)> {
            let meta = std::fs::metadata(p)?;
            if !meta.is_file() {
                bail!("The source is not a regular file.");
            }
            let modified = meta
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            Ok((meta.len(), modified))
        };
        let before = stamp(&canonical)?;
        let (sha256, hashed_len) = sha256_file(&canonical)?;
        let after = stamp(&canonical)?;
        if before != after || hashed_len != before.0 {
            bail!("The source changed while it was being hashed.");
        }
        Ok(Self {
            canonical_url: file_url_from_path(&canonical, false),
            file_resource_identifier: None,
            filename_at_creation: canonical
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            byte_count: before.0 as i64,
            content_modification_date: (before.1 * 1000) as f64,
            pixel_width: pixel_size.map(|(w, _)| i64::from(w)),
            pixel_height: pixel_size.map(|(_, h)| i64::from(h)),
            exif_orientation: exif_orientation.map(i64::from),
            sha256,
            hash_completed_at: now_ms(),
        })
    }

    pub fn path(&self) -> Option<PathBuf> {
        path_from_file_url(&self.canonical_url)
    }

    /// `relationship(to:) == .exactRevision` for two captures of the same path.
    pub fn is_exact_revision_of(&self, other: &Self) -> bool {
        self.canonical_url == other.canonical_url
            && self.byte_count == other.byte_count
            && self.content_modification_date == other.content_modification_date
            && self.sha256 == other.sha256
    }

    fn is_valid(&self) -> bool {
        self.canonical_url.starts_with("file://") && self.byte_count >= 0 && is_sha256(&self.sha256)
    }
}

// ---------------------------------------------------------------------------------------------
// Export snapshot
// ---------------------------------------------------------------------------------------------

/// `DeadlineExportSnapshot`; enum values are Swift raw values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSnapshot {
    pub sdr_format: String,
    pub sdr_quality: f64,
    pub sdr_gamut: String,
    pub hdr_format: String,
    pub hdr_quality: f64,
    pub hdr_gamut: String,
    pub tiff_compression: String,
    pub resolution_limit: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub maximum_output_byte_count: Option<i64>,
}

pub const SDR_FORMATS: [&str; 7] = ["jpeg", "png", "tiff", "heic", "avif", "avifFFmpeg", "jxl"];
pub const HDR_FORMATS: [&str; 7] = [
    "jpegGainMap",
    "heic10bit",
    "avif10bit",
    "avifFFmpeg10bit",
    "jxl",
    "tiff16bit",
    "png16bit",
];
pub const GAMUTS: [&str; 4] = ["sRGB", "displayP3", "rec2020", "adobeRGB"];
pub const RESOLUTION_LIMITS: [&str; 6] = [
    "original",
    "pixels6000",
    "pixels4000",
    "pixels3000",
    "pixels2048",
    "pixels1600",
];

/// `DeliveryStagingProductionCapabilities`: what the staged renderer can produce.
pub const PRODUCTION_SDR_FORMATS: [&str; 2] = ["jpeg", "tiff"];
pub const PRODUCTION_HDR_FORMATS: [&str; 2] = ["jpegGainMap", "tiff16bit"];
pub const PRODUCTION_SDR_GAMUTS: [&str; 4] = ["sRGB", "displayP3", "rec2020", "adobeRGB"];
pub const PRODUCTION_HDR_GAMUTS: [&str; 3] = ["sRGB", "displayP3", "rec2020"];

impl ExportSnapshot {
    pub fn from_json(value: &Value) -> Result<Self> {
        let snapshot: Self =
            serde_json::from_value(value.clone()).context("The export snapshot is invalid.")?;
        let known = SDR_FORMATS.contains(&snapshot.sdr_format.as_str())
            && HDR_FORMATS.contains(&snapshot.hdr_format.as_str())
            && GAMUTS.contains(&snapshot.sdr_gamut.as_str())
            && GAMUTS.contains(&snapshot.hdr_gamut.as_str())
            && ["none", "lzw", "zip"].contains(&snapshot.tiff_compression.as_str())
            && RESOLUTION_LIMITS.contains(&snapshot.resolution_limit.as_str());
        if !known {
            bail!("The export snapshot names an unknown format, gamut or limit.");
        }
        Ok(snapshot)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// `DeadlineExportSnapshot(AdvancedExportConfiguration)` for this app's current export
    /// settings, the live `photo-agent.export.current.v1` reference.
    pub fn from_preset(preset: &crate::export::ExportPreset) -> Self {
        use crate::export::{ExportColorSpace, ExportFormat};
        let sdr_format = match preset.format {
            ExportFormat::Jpeg => "jpeg",
            ExportFormat::Png => "png",
            ExportFormat::Tiff => "tiff",
            ExportFormat::Avif => "avif",
            ExportFormat::Jxl => "jxl",
        };
        let gamut = match preset.color_space {
            ExportColorSpace::Srgb => "sRGB",
            ExportColorSpace::DisplayP3 => "displayP3",
            ExportColorSpace::AdobeRgb => "adobeRGB",
            ExportColorSpace::Rec2020 => "rec2020",
        };
        let resolution_limit = match preset.max_long_edge {
            Some(6000) => "pixels6000",
            Some(4000) => "pixels4000",
            Some(3000) => "pixels3000",
            Some(2048) => "pixels2048",
            Some(1600) => "pixels1600",
            _ => "original",
        };
        let quality = f64::from(preset.jpeg_quality.clamp(1, 100)) / 100.0;
        Self {
            sdr_format: sdr_format.into(),
            sdr_quality: quality,
            sdr_gamut: gamut.into(),
            hdr_format: "jpegGainMap".into(),
            hdr_quality: quality,
            hdr_gamut: "displayP3".into(),
            tiff_compression: "lzw".into(),
            resolution_limit: resolution_limit.into(),
            maximum_output_byte_count: None,
        }
    }

    pub fn maximum_dimension(&self) -> Option<u32> {
        match self.resolution_limit.as_str() {
            "pixels6000" => Some(6000),
            "pixels4000" => Some(4000),
            "pixels3000" => Some(3000),
            "pixels2048" => Some(2048),
            "pixels1600" => Some(1600),
            _ => None,
        }
    }

    pub fn extension(&self, is_hdr: bool) -> &'static str {
        if is_hdr {
            match self.hdr_format.as_str() {
                "jpegGainMap" => "jpg",
                "heic10bit" => "heic",
                "avif10bit" | "avifFFmpeg10bit" => "avif",
                "jxl" => "jxl",
                "tiff16bit" => "tiff",
                _ => "png",
            }
        } else {
            match self.sdr_format.as_str() {
                "jpeg" => "jpg",
                "png" => "png",
                "tiff" => "tiff",
                "heic" => "heic",
                "avif" | "avifFFmpeg" => "avif",
                _ => "jxl",
            }
        }
    }

    /// A short human summary for the confirmation sheet.
    pub fn summary(&self) -> String {
        let format = match self.sdr_format.as_str() {
            "jpeg" => "JPEG",
            "tiff" => "TIFF",
            "png" => "PNG",
            "heic" => "HEIC",
            "jxl" => "JPEG XL",
            _ => "AVIF",
        };
        let size = self
            .maximum_dimension()
            .map(|d| format!(", max {d} px"))
            .unwrap_or_default();
        format!("{format} {}%{size}", (self.sdr_quality * 100.0).round() as i64)
    }
}

// ---------------------------------------------------------------------------------------------
// Plan
// ---------------------------------------------------------------------------------------------

/// `DeadlinePreflightRevisionToken`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionToken {
    pub selection_source_revision: u64,
    pub metadata_revision: u64,
    pub profile_revision: u64,
    pub resource_revision: u64,
    pub rename_environment_revision: u64,
    pub export_capability_revision: u64,
    pub delivery_snapshot_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueSnapshot {
    pub id: String,
    /// `blocker`, `warning` or `information`.
    pub severity: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub image_index: Option<usize>,
    /// `DeadlinePreflightIssueCode` as Swift encodes it.
    pub code: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageResultSnapshot {
    pub image_index: usize,
    #[serde(rename = "issueIDs")]
    pub issue_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightSnapshot {
    pub revision: RevisionToken,
    pub issues: Vec<IssueSnapshot>,
    pub image_results: Vec<ImageResultSnapshot>,
    /// SwiftUI's `RenamePlan`, kept verbatim. This app's plans leave it out (the output names
    /// are frozen in the items).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub rename_plan: Option<Value>,
}

impl PreflightSnapshot {
    pub fn blocker_count(&self) -> usize {
        self.issues.iter().filter(|i| i.severity == "blocker").count()
    }

    pub fn warning_ids(&self) -> Vec<String> {
        self.issues
            .iter()
            .filter(|i| i.severity == "warning")
            .map(|i| i.id.clone())
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderWriteSnapshot {
    pub export: ExportSnapshot,
    pub metadata_write_strategy: String,
    pub gps_policy: String,
    pub verification_fields: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationSnapshot {
    pub connection_identifier: String,
    pub resolved_remote_path: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanVoiceMemo {
    pub source_revision: SourceRevision,
    pub output_filename: String,
    pub staged_relative_path: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub item_index: usize,
    pub source_revision: SourceRevision,
    /// SwiftUI `IPTCMetadata` (see `iptc_json`), with no Camera Raw settings or orientation.
    pub resolved_metadata: Value,
    pub output_filename: String,
    pub staged_relative_path: String,
    #[serde(rename = "isHDR")]
    pub is_hdr: bool,
    /// SwiftUI `DevelopVersionSnapshot`, kept verbatim. This app's plans leave it out.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub develop_snapshot: Option<Value>,
    pub stage_input_fingerprint: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub voice_memo: Option<PlanVoiceMemo>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryPlan {
    pub schema_version: i64,
    pub fingerprint: String,
    /// The complete `DeadlineProfile` as SwiftUI encodes it.
    pub profile: Value,
    pub preflight: PreflightSnapshot,
    pub render_and_write: RenderWriteSnapshot,
    pub destination: DestinationSnapshot,
    #[serde(rename = "acceptedWarningIDs")]
    pub accepted_warning_ids: Vec<String>,
    pub items: Vec<PlanItem>,
}

/// `DeliveryPlanningService.stageFingerprint`.
pub fn stage_fingerprint(item: &PlanItem, render_and_write: &RenderWriteSnapshot) -> String {
    let mut payload = serde_json::Map::new();
    let item_value = serde_json::to_value(item).unwrap_or(Value::Null);
    if let Value::Object(fields) = item_value {
        for (key, value) in fields {
            if key != "stageInputFingerprint" {
                payload.insert(key, value);
            }
        }
    }
    payload.insert(
        "renderAndWrite".into(),
        serde_json::to_value(render_and_write).unwrap_or(Value::Null),
    );
    fingerprint_value(&Value::Object(payload))
}

impl DeliveryPlan {
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// `planFingerprint(for:)`: every field but the fingerprint itself.
    pub fn compute_fingerprint(&self) -> String {
        let mut value = self.to_value();
        if let Value::Object(map) = &mut value {
            map.remove("fingerprint");
        }
        fingerprint_value(&value)
    }

    pub fn profile_id(&self) -> String {
        self.profile
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    pub fn profile_name(&self) -> String {
        self.profile
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    pub fn voice_memo_policy(&self) -> &str {
        self.profile
            .get("voiceMemoDeliveryPolicy")
            .and_then(Value::as_str)
            .unwrap_or("exclude")
    }

    /// `DeliveryPlanIO.encode`: validated, pretty, sorted, unescaped slashes, trailing newline.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate_frozen()?;
        let mut bytes = to_swift_json(&self.to_value(), SwiftJsonFormat::PRETTY_SORTED_UNESCAPED)
            .into_bytes();
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// `DeliveryPlanIO.decode`.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_PLAN_BYTES {
            bail!(
                "The delivery plan is {} bytes; the maximum supported size is {MAX_PLAN_BYTES} bytes.",
                bytes.len()
            );
        }
        let value: Value = serde_json::from_slice(bytes).context("The delivery plan is not JSON.")?;
        let version = value
            .get("schemaVersion")
            .and_then(Value::as_i64)
            .ok_or_else(|| anyhow!("The delivery plan has no schema version."))?;
        if version > PLAN_SCHEMA {
            return Err(anyhow!(NewerSchema));
        }
        let plan: Self = serde_json::from_value(value).context("The delivery plan is invalid.")?;
        plan.validate_frozen()?;
        Ok(plan)
    }

    /// `DeliveryPlanningService.validateFrozenPlan`.
    pub fn validate_frozen(&self) -> Result<()> {
        let invalid = || anyhow!("The frozen delivery plan is invalid.");
        if !(1..=PLAN_SCHEMA).contains(&self.schema_version)
            || self.items.is_empty()
            || self.preflight.blocker_count() != 0
        {
            return Err(invalid());
        }
        let profile = crate::deadline_profile_store::SwiftDeadlineProfile::from_json(&self.profile)?;
        profile.validate()?;
        let mut sorted = self.accepted_warning_ids.clone();
        sorted.sort();
        let unique: HashSet<&String> = self.accepted_warning_ids.iter().collect();
        let warnings: HashSet<String> = self.preflight.warning_ids().into_iter().collect();
        let accepted: HashSet<String> = self.accepted_warning_ids.iter().cloned().collect();
        if sorted != self.accepted_warning_ids
            || unique.len() != self.accepted_warning_ids.len()
            || accepted != warnings
        {
            return Err(invalid());
        }
        let destination_ok = profile.destination().is_some_and(|(connection, _)| {
            connection == self.destination.connection_identifier
        }) && is_canonical_connection_identifier(&self.destination.connection_identifier)
            && is_safe_resolved_remote_path(&self.destination.resolved_remote_path);
        if !destination_ok {
            bail!("The plan destination does not match its profile.");
        }
        if let Some(Value::Object(export)) = self.profile.get("export")
            && let Some(snapshot) = export.get("snapshot").and_then(|s| s.get("_0"))
            && ExportSnapshot::from_json(snapshot).ok().as_ref() != Some(&self.render_and_write.export)
        {
            bail!("The plan export settings do not match its profile.");
        }
        let rw = &self.render_and_write;
        let profile_strategy = self.profile.get("metadataWriteStrategy").and_then(Value::as_str);
        let profile_gps = self.profile.get("gpsPolicy").and_then(Value::as_str);
        if profile_strategy != Some(rw.metadata_write_strategy.as_str())
            || profile_gps != Some(rw.gps_policy.as_str())
            || rw.export.maximum_output_byte_count.is_some_and(|m| m <= 0)
            || rw.verification_fields != WRITABLE_FIELDS
        {
            bail!("The plan write settings do not match its profile.");
        }

        let policy = self.voice_memo_policy();
        let mut sources = HashSet::new();
        let mut outputs = HashSet::new();
        for (expected, item) in self.items.iter().enumerate() {
            let meta = &item.resolved_metadata;
            if item.item_index != expected
                || !item.source_revision.is_valid()
                || item.output_filename != item.staged_relative_path
                || !is_valid_output_filename(&item.output_filename)
                || meta.get("cameraRaw").is_some_and(|v| !v.is_null())
                || meta.get("exifOrientation").is_some_and(|v| !v.is_null())
            {
                return Err(invalid());
            }
            if let Some(memo) = &item.voice_memo {
                let wav = memo
                    .source_revision
                    .path()
                    .and_then(|p| p.extension().map(|e| e.to_string_lossy().to_lowercase()))
                    .as_deref()
                    == Some("wav");
                if policy == "exclude"
                    || !memo.source_revision.is_valid()
                    || !wav
                    || memo.output_filename != memo.staged_relative_path
                    || !is_valid_output_filename(&memo.output_filename)
                    || !outputs.insert(output_key(&memo.output_filename))
                {
                    return Err(invalid());
                }
            } else if policy == "require" {
                return Err(invalid());
            }
            if rw.gps_policy == "remove"
                && (meta.get("latitude").is_some_and(|v| !v.is_null())
                    || meta.get("longitude").is_some_and(|v| !v.is_null()))
            {
                return Err(invalid());
            }
            if !sources.insert(item.source_revision.canonical_url.clone())
                || !outputs.insert(output_key(&item.output_filename))
                || item.stage_input_fingerprint != stage_fingerprint(item, rw)
            {
                return Err(invalid());
            }
        }
        let results_ok = self.preflight.image_results.len() == self.items.len()
            && self
                .preflight
                .image_results
                .iter()
                .enumerate()
                .all(|(i, r)| r.image_index == i);
        // Schema-1 plans carry a legacy fingerprint over a schema-1 profile; only schema 2 is
        // recomputed here (this app never writes schema 1).
        let fingerprint_ok = self.schema_version == PLAN_SCHEMA
            && self.fingerprint == self.compute_fingerprint();
        if !results_ok || !fingerprint_ok {
            bail!("The delivery plan fingerprint does not match its contents.");
        }
        Ok(())
    }
}

/// Marker error: a document from a newer app version (open read-only, never replace).
#[derive(Debug)]
pub struct NewerSchema;

impl std::fmt::Display for NewerSchema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("A delivery workflow was created by a newer app version.")
    }
}

impl std::error::Error for NewerSchema {}

fn output_key(name: &str) -> String {
    crate::swift_text::normalize(name, crate::swift_text::NormalizationForm::Nfc).to_lowercase()
}

/// `isValidOutputFilename`.
pub fn is_valid_output_filename(filename: &str) -> bool {
    let n = crate::swift_text::normalize(filename, crate::swift_text::NormalizationForm::Nfc);
    !n.is_empty()
        && n != "."
        && n != ".."
        && n.len() <= 255
        && !n.contains('/')
        && !n.contains(':')
        && !n.contains('\0')
        && crate::swift_text::trim_whitespace(&n) == n
}

/// `isCanonicalConnectionIdentifier`: a lowercase UUID.
pub fn is_canonical_connection_identifier(identifier: &str) -> bool {
    uuid::Uuid::parse_str(identifier)
        .is_ok_and(|id| id.hyphenated().to_string() == identifier)
}

/// `isSafeResolvedRemotePath`.
pub fn is_safe_resolved_remote_path(path: &str) -> bool {
    let trimmed = crate::swift_text::trim_whitespace(path);
    !trimmed.is_empty()
        && trimmed == path
        && trimmed.starts_with('/')
        && !trimmed.starts_with("//")
        && !trimmed.contains(['\0', '\r', '\n', '\\', '?', '#'])
        && !trimmed.contains("://")
        && trimmed.split('/').all(|c| c != "." && c != "..")
}

/// `remotePathState` of the live preflight adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemotePathState {
    Valid(String),
    Invalid(String),
    UnresolvedVariables(Vec<String>),
}

pub fn remote_path_state(template: &str) -> RemotePathState {
    let trimmed = crate::swift_text::trim_whitespace(template);
    if trimmed.is_empty() {
        return RemotePathState::Invalid("The remote path is empty.".into());
    }
    let mut variables = Vec::new();
    let mut rest = trimmed;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let variable = crate::swift_text::trim_whitespace(&after[..close]);
        if !variable.is_empty() {
            variables.push(variable.to_string());
        }
        rest = &after[close + 1..];
    }
    if !variables.is_empty() {
        return RemotePathState::UnresolvedVariables(variables);
    }
    let safe = trimmed == template
        && trimmed.starts_with('/')
        && !trimmed.starts_with("//")
        && !trimmed.contains(['\\', '?', '#'])
        && !trimmed.contains("://")
        && !trimmed.chars().any(crate::swift_text::is_control_character)
        && trimmed.split('/').all(|c| c != "." && c != "..");
    if safe {
        RemotePathState::Valid(trimmed.to_string())
    } else {
        RemotePathState::Invalid("The remote path is not a safe absolute directory.".into())
    }
}

/// `outputFilename(...)`: the planned stem plus the export format's extension.
pub fn output_filename(stem: &str, is_hdr: bool, export: &ExportSnapshot) -> Option<String> {
    let name = format!("{stem}.{}", export.extension(is_hdr));
    is_valid_output_filename(&name).then_some(name)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub const CONNECTION: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    /// A unique temp directory removed on drop.
    pub struct TestDir(pub PathBuf);

    impl TestDir {
        pub fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "apa-delivery-{tag}-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(canonical_path(&dir).unwrap())
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn profile_json() -> Value {
        let mut profile = crate::deadline_profile_store::SwiftDeadlineProfile::new(
            "6F9619FF-8B86-D011-B42D-00C04FC964FF".into(),
            "Wire",
        )
        .to_json();
        profile["destination"] =
            json!({"connectionIdentifier": CONNECTION, "remotePathTemplate": "/incoming"});
        profile["gpsPolicy"] = json!("remove");
        profile
    }

    pub fn export() -> ExportSnapshot {
        ExportSnapshot {
            sdr_format: "jpeg".into(),
            sdr_quality: 0.9,
            sdr_gamut: "sRGB".into(),
            hdr_format: "jpegGainMap".into(),
            hdr_quality: 0.9,
            hdr_gamut: "displayP3".into(),
            tiff_compression: "lzw".into(),
            resolution_limit: "pixels2048".into(),
            maximum_output_byte_count: None,
        }
    }

    /// A valid one-item plan over a real temp file.
    pub fn sample_plan(source: &Path) -> DeliveryPlan {
        let render = RenderWriteSnapshot {
            export: export(),
            metadata_write_strategy: "stagedCopies".into(),
            gps_policy: "remove".into(),
            verification_fields: WRITABLE_FIELDS.iter().map(|s| s.to_string()).collect(),
        };
        let mut item = PlanItem {
            item_index: 0,
            source_revision: SourceRevision::capture(source, Some((64, 48)), Some(1)).unwrap(),
            resolved_metadata: json!({"title": "Headline", "keywords": ["a"]}),
            output_filename: "photo.jpg".into(),
            staged_relative_path: "photo.jpg".into(),
            is_hdr: false,
            develop_snapshot: None,
            stage_input_fingerprint: String::new(),
            voice_memo: None,
        };
        item.stage_input_fingerprint = stage_fingerprint(&item, &render);
        let warning = "batch:9:0".to_string();
        let mut plan = DeliveryPlan {
            schema_version: PLAN_SCHEMA,
            fingerprint: String::new(),
            profile: profile_json(),
            preflight: PreflightSnapshot {
                revision: RevisionToken::default(),
                issues: vec![IssueSnapshot {
                    id: warning.clone(),
                    severity: "warning".into(),
                    image_index: None,
                    code: json!({"connectionReachabilityUnknown": {"identifier": CONNECTION}}),
                }],
                image_results: vec![ImageResultSnapshot {
                    image_index: 0,
                    issue_ids: vec![],
                }],
                rename_plan: None,
            },
            render_and_write: render,
            destination: DestinationSnapshot {
                connection_identifier: CONNECTION.into(),
                resolved_remote_path: "/incoming".into(),
            },
            accepted_warning_ids: vec![warning],
            items: vec![item],
        };
        plan.fingerprint = plan.compute_fingerprint();
        plan
    }

    #[test]
    fn plan_round_trips_and_validates_like_swiftui() {
        let dir = TestDir::new("plan");
        let source = dir.path().join("photo.jpg");
        std::fs::write(&source, b"source bytes").unwrap();
        let plan = sample_plan(&source);
        plan.validate_frozen().unwrap();
        let bytes = plan.encode().unwrap();
        assert!(bytes.ends_with(b"}\n"));
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("\"isHDR\" : false"), "{text}");
        assert!(text.contains("\"acceptedWarningIDs\""));
        assert!(text.contains("\"canonicalURL\" : \"file:///"), "slashes stay unescaped");
        let decoded = DeliveryPlan::decode(&bytes).unwrap();
        assert_eq!(decoded, plan);

        // Any change breaks the fingerprint or a cross-check.
        let mut tampered = plan.clone();
        tampered.items[0].output_filename = "other.jpg".into();
        tampered.items[0].staged_relative_path = "other.jpg".into();
        assert!(tampered.validate_frozen().is_err());
        let mut unaccepted = plan.clone();
        unaccepted.accepted_warning_ids.clear();
        unaccepted.fingerprint = unaccepted.compute_fingerprint();
        assert!(unaccepted.validate_frozen().is_err());
        let mut gps = plan.clone();
        gps.items[0].resolved_metadata = json!({"latitude": 59.9, "keywords": []});
        gps.items[0].stage_input_fingerprint = stage_fingerprint(&gps.items[0], &gps.render_and_write);
        gps.fingerprint = gps.compute_fingerprint();
        assert!(gps.validate_frozen().is_err(), "GPS must be removed");

        let mut newer = plan.to_value();
        newer["schemaVersion"] = json!(3);
        let err = DeliveryPlan::decode(&serde_json::to_vec(&newer).unwrap()).unwrap_err();
        assert!(err.downcast_ref::<NewerSchema>().is_some());
    }

    #[test]
    fn fingerprints_use_swift_number_and_key_encoding() {
        let value = json!({"b": 0.9, "a": "x/y", "c": 1_700_000_000_000_i64, "d": 1.5e-7});
        assert_eq!(
            to_swift_json(&value, FINGERPRINT_FORMAT),
            r#"{"a":"x/y","b":0.9,"c":1700000000000,"d":1.5e-07}"#
        );
    }

    #[test]
    fn remote_paths_and_names_follow_swiftui_rules() {
        assert_eq!(remote_path_state("/in/{date}"), RemotePathState::UnresolvedVariables(vec!["date".into()]));
        assert!(matches!(remote_path_state(" /in"), RemotePathState::Invalid(_)));
        assert!(matches!(remote_path_state("/in/../x"), RemotePathState::Invalid(_)));
        assert_eq!(remote_path_state("/in/desk"), RemotePathState::Valid("/in/desk".into()));
        assert!(!is_safe_resolved_remote_path("//host/x"));
        assert!(!is_valid_output_filename("a:b.jpg"));
        assert!(!is_valid_output_filename(" a.jpg"));
        assert!(is_canonical_connection_identifier(CONNECTION));
        assert!(!is_canonical_connection_identifier(&CONNECTION.to_uppercase()));
        let mut tiff = export();
        tiff.sdr_format = "tiff".into();
        assert_eq!(output_filename("IMG_1", false, &tiff).as_deref(), Some("IMG_1.tiff"));
        assert_eq!(output_filename("IMG_1", true, &export()).as_deref(), Some("IMG_1.jpg"));
    }
}
