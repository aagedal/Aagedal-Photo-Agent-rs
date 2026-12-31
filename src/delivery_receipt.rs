//! SwiftUI's `DeliveryReceipt` (Models/DeliveryReceipt.swift, schema 3): privacy-preserving
//! evidence for one completed delivery batch. No credentials, captions, names or places, only
//! content hashes, sizes, render facts and acknowledgement states.
//!
//! JSON matches SwiftUI's encoder: camelCase keys, ISO-8601 dates without fractions, Swift
//! `uuidString` ids, identifier lists sorted and unique, items sorted by folded delivered name.
//! Dependency-light so the MCP helper can list receipts too.

#![allow(dead_code)] // Shared with the MCP helper, which only lists receipts.

use std::collections::HashSet;

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::swift_text::fold_case_diacritic_width;

pub const RECEIPT_SCHEMA: i64 = 3;
pub const DOCUMENT_SCHEMA: i64 = 2;

/// `DeadlineVoiceMemoDeliveryPolicy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VoiceMemoDeliveryPolicy {
    #[default]
    Exclude,
    IncludeWhenAvailable,
    Require,
}

impl VoiceMemoDeliveryPolicy {
    pub const ALL: [Self; 3] = [Self::Exclude, Self::IncludeWhenAvailable, Self::Require];

    pub fn raw(self) -> &'static str {
        match self {
            Self::Exclude => "exclude",
            Self::IncludeWhenAvailable => "includeWhenAvailable",
            Self::Require => "require",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.raw() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Exclude => crate::tr!("Exclude voice memos"),
            Self::IncludeWhenAvailable => crate::tr!("Include when available"),
            Self::Require => crate::tr!("Require for every image"),
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Exclude => crate::tr!("WAV companions are never staged or sent."),
            Self::IncludeWhenAvailable => {
                crate::tr!("Proven WAV companions are sent; images without one remain eligible.")
            }
            Self::Require => crate::tr!("Every image must have a proven, readable WAV companion before Send."),
        }
    }
}

/// `DeliveryTransportSecurity` (FTPConnection.swift).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportSecurity {
    /// `sftp`, `explicitFTPS` or `ftp`.
    pub protocol_kind: String,
    pub verification_enabled: bool,
}

impl TransportSecurity {
    pub fn evidence_description(&self) -> String {
        let name = match self.protocol_kind.as_str() {
            "sftp" => "SFTP",
            "explicitFTPS" => "FTPS",
            _ => "FTP",
        };
        if self.verification_enabled {
            crate::tr!("%@ · verification on", name)
        } else {
            crate::tr!("%@ · verification off", name)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptDestination {
    /// Lowercase connection UUID.
    pub identifier: String,
    pub path: String,
    pub transport_security: Option<TransportSecurity>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceIdentity {
    pub sha256: String,
    pub byte_size: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationOutcome {
    NotPerformed,
    Verified,
    VerifiedWithWarnings,
    Failed,
}

impl VerificationOutcome {
    const ALL: [Self; 4] = [
        Self::NotPerformed,
        Self::Verified,
        Self::VerifiedWithWarnings,
        Self::Failed,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            Self::NotPerformed => "notPerformed",
            Self::Verified => "verified",
            Self::VerifiedWithWarnings => "verifiedWithWarnings",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetadataVerification {
    pub outcome: VerificationOutcome,
    /// `IPTCMetadataVerificationField` raw values.
    pub controlled_field_identifiers: Vec<String>,
    pub issue_identifiers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderSettings {
    pub format_identifier: String,
    pub color_space_identifier: String,
    pub pixel_width: i64,
    pub pixel_height: i64,
    pub bit_depth: Option<i64>,
    pub quality: Option<i64>,
    pub maximum_output_byte_count: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadStatus {
    NotAttempted,
    ProtocolAcknowledged,
    Rejected,
}

impl UploadStatus {
    const ALL: [Self; 3] = [
        Self::NotAttempted,
        Self::ProtocolAcknowledged,
        Self::Rejected,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            Self::NotAttempted => "notAttempted",
            Self::ProtocolAcknowledged => "protocolAcknowledged",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadAcknowledgement {
    pub status: UploadStatus,
    pub acknowledged_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteStatStatus {
    NotRequested,
    Unavailable,
    MatchesDeliveredByteSize,
    DoesNotMatchDeliveredByteSize,
    NotVisibleAfterUpload,
}

impl RemoteStatStatus {
    const ALL: [Self; 5] = [
        Self::NotRequested,
        Self::Unavailable,
        Self::MatchesDeliveredByteSize,
        Self::DoesNotMatchDeliveredByteSize,
        Self::NotVisibleAfterUpload,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            Self::NotRequested => "notRequested",
            Self::Unavailable => "unavailable",
            Self::MatchesDeliveredByteSize => "matchesDeliveredByteSize",
            Self::DoesNotMatchDeliveredByteSize => "doesNotMatchDeliveredByteSize",
            Self::NotVisibleAfterUpload => "notVisibleAfterUpload",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteStatAcknowledgement {
    pub status: RemoteStatStatus,
    pub checked_at: Option<DateTime<Utc>>,
    pub observed_byte_size: Option<i64>,
}

impl RemoteStatAcknowledgement {
    pub fn not_requested() -> Self {
        Self {
            status: RemoteStatStatus::NotRequested,
            checked_at: None,
            observed_byte_size: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptVoiceMemo {
    pub source_identity: SourceIdentity,
    pub delivered_filename: String,
    pub delivered_sha256: String,
    pub delivered_byte_size: i64,
    pub upload_acknowledgement: UploadAcknowledgement,
    pub remote_stat_acknowledgement: RemoteStatAcknowledgement,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptItem {
    pub source_identity: SourceIdentity,
    pub delivered_filename: String,
    pub delivered_sha256: String,
    pub delivered_byte_size: i64,
    pub metadata_verification: MetadataVerification,
    pub render_settings: RenderSettings,
    pub upload_acknowledgement: UploadAcknowledgement,
    pub remote_stat_acknowledgement: RemoteStatAcknowledgement,
    pub accepted_warning_identifiers: Vec<String>,
    pub voice_memo: Option<ReceiptVoiceMemo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryReceipt {
    /// Uppercase UUIDs (Swift `uuidString`).
    pub id: String,
    pub batch_identifier: String,
    pub profile_identifier: String,
    pub marketing_version: String,
    pub build_number: String,
    pub started_at: DateTime<Utc>,
    pub completed_at: DateTime<Utc>,
    pub destination: ReceiptDestination,
    pub accepted_warning_identifiers: Vec<String>,
    pub voice_memo_delivery_policy: VoiceMemoDeliveryPolicy,
    pub items: Vec<ReceiptItem>,
    /// Receipt-level keys this app doesn't model.
    pub extra: Map<String, Value>,
}

/// `DeliveryReceiptListEntry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptListEntry {
    pub id: String,
    pub batch_identifier: String,
    pub profile_identifier: String,
    pub completed_at: DateTime<Utc>,
    pub destination_identifier: String,
    pub destination_path: String,
    pub item_count: usize,
    pub upload_acknowledged_count: usize,
    pub remote_size_matched_count: usize,
    pub warning_count: usize,
}

impl ReceiptListEntry {
    /// `DeliveryReceiptActivityStatus.title` for a list entry (Activity's `makeSummary`).
    pub fn status_title(&self) -> &'static str {
        if self.upload_acknowledged_count < self.item_count {
            crate::tr!("Evidence incomplete")
        } else if self.warning_count > 0 {
            crate::tr!("Completed with accepted warnings")
        } else {
            crate::tr!("Complete evidence")
        }
    }

    /// `DeliveryReceiptActivitySummary.evidenceSummary`.
    pub fn evidence_summary(&self) -> String {
        let n = self.item_count;
        let (uploads, matched) = (self.upload_acknowledged_count, self.remote_size_matched_count);
        if n == 1 {
            crate::tr!(
                "1 item · %lld/1 upload acknowledged · %lld/1 remote size matched",
                uploads,
                matched
            )
        } else {
            crate::tr!(
                "%lld items · %lld/%lld upload acknowledged · %lld/%lld remote size matched",
                n,
                uploads,
                n,
                matched,
                n
            )
        }
    }

    /// The MCP tool's JSON (ids lowercase, as SwiftUI shows them).
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id.to_ascii_lowercase(),
            "batchIdentifier": self.batch_identifier.to_ascii_lowercase(),
            "profileIdentifier": self.profile_identifier.to_ascii_lowercase(),
            "completedAt": iso8601(self.completed_at),
            "destinationIdentifier": self.destination_identifier,
            "destinationPath": self.destination_path,
            "itemCount": self.item_count,
            "uploadAcknowledgedCount": self.upload_acknowledged_count,
            "remoteSizeMatchedCount": self.remote_size_matched_count,
            "warningCount": self.warning_count,
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

pub fn iso8601(date: DateTime<Utc>) -> String {
    date.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn parse_date(value: &Value, field: &str) -> Result<DateTime<Utc>> {
    let text = value
        .as_str()
        .ok_or_else(|| anyhow!("{field} must be an ISO-8601 date"))?;
    DateTime::parse_from_rfc3339(text)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|_| anyhow!("{field} must be an ISO-8601 date"))
}

fn uuid_field(object: &Map<String, Value>, key: &str) -> Result<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .map(|u| u.to_string().to_ascii_uppercase())
        .ok_or_else(|| anyhow!("{key} must be a UUID"))
}

fn object<'a>(value: &'a Value, field: &str) -> Result<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| anyhow!("{field} must be an object"))
}

fn get<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a Value> {
    object.get(key).ok_or_else(|| anyhow!("missing {key}"))
}

fn string(object: &Map<String, Value>, key: &str) -> Result<String> {
    get(object, key)?
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow!("{key} must be a string"))
}

fn int(object: &Map<String, Value>, key: &str) -> Result<i64> {
    get(object, key)?
        .as_i64()
        .ok_or_else(|| anyhow!("{key} must be an integer"))
}

fn optional<T>(
    object: &Map<String, Value>,
    key: &str,
    parse: impl FnOnce(&Value) -> Result<T>,
) -> Result<Option<T>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => parse(value).map(Some),
    }
}

fn strings(value: &Value, field: &str) -> Result<Vec<String>> {
    value
        .as_array()
        .ok_or_else(|| anyhow!("{field} must be a list"))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .ok_or_else(|| anyhow!("{field} must hold strings"))
        })
        .collect()
}

fn raw_enum<T: Copy>(
    all: &[T],
    raw: fn(T) -> &'static str,
    value: &Value,
    field: &str,
) -> Result<T> {
    let text = value
        .as_str()
        .ok_or_else(|| anyhow!("{field} must be a string"))?;
    all.iter()
        .copied()
        .find(|v| raw(*v) == text)
        .ok_or_else(|| anyhow!("unknown {field} {text}"))
}

fn sorted_unique(values: &[String]) -> Vec<String> {
    let mut v = values.to_vec();
    v.sort();
    v.dedup();
    v
}

fn insert_optional(object: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        object.insert(key.into(), value);
    }
}

// ---------------------------------------------------------------------------------------------
// Decoding and encoding
// ---------------------------------------------------------------------------------------------

fn source_identity(value: &Value) -> Result<SourceIdentity> {
    let o = object(value, "sourceIdentity")?;
    Ok(SourceIdentity {
        sha256: string(o, "sha256")?,
        byte_size: int(o, "byteSize")?,
    })
}

fn source_identity_json(s: &SourceIdentity) -> Value {
    json!({"sha256": s.sha256, "byteSize": s.byte_size})
}

fn upload_ack(value: &Value) -> Result<UploadAcknowledgement> {
    let o = object(value, "uploadAcknowledgement")?;
    Ok(UploadAcknowledgement {
        status: raw_enum(
            &UploadStatus::ALL,
            UploadStatus::raw,
            get(o, "status")?,
            "upload status",
        )?,
        acknowledged_at: optional(o, "acknowledgedAt", |v| parse_date(v, "acknowledgedAt"))?,
    })
}

fn upload_ack_json(a: &UploadAcknowledgement) -> Value {
    let mut o = Map::new();
    o.insert("status".into(), json!(a.status.raw()));
    insert_optional(
        &mut o,
        "acknowledgedAt",
        a.acknowledged_at.map(|d| json!(iso8601(d))),
    );
    Value::Object(o)
}

fn remote_ack(value: &Value) -> Result<RemoteStatAcknowledgement> {
    let o = object(value, "remoteStatAcknowledgement")?;
    Ok(RemoteStatAcknowledgement {
        status: raw_enum(
            &RemoteStatStatus::ALL,
            RemoteStatStatus::raw,
            get(o, "status")?,
            "remote stat status",
        )?,
        checked_at: optional(o, "checkedAt", |v| parse_date(v, "checkedAt"))?,
        observed_byte_size: optional(o, "observedByteSize", |v| {
            v.as_i64()
                .ok_or_else(|| anyhow!("observedByteSize must be an integer"))
        })?,
    })
}

fn remote_ack_json(a: &RemoteStatAcknowledgement) -> Value {
    let mut o = Map::new();
    o.insert("status".into(), json!(a.status.raw()));
    insert_optional(&mut o, "checkedAt", a.checked_at.map(|d| json!(iso8601(d))));
    insert_optional(
        &mut o,
        "observedByteSize",
        a.observed_byte_size.map(|n| json!(n)),
    );
    Value::Object(o)
}

fn voice_memo(value: &Value) -> Result<ReceiptVoiceMemo> {
    let o = object(value, "voiceMemo")?;
    Ok(ReceiptVoiceMemo {
        source_identity: source_identity(get(o, "sourceIdentity")?)?,
        delivered_filename: string(o, "deliveredFilename")?,
        delivered_sha256: string(o, "deliveredSHA256")?,
        delivered_byte_size: int(o, "deliveredByteSize")?,
        upload_acknowledgement: upload_ack(get(o, "uploadAcknowledgement")?)?,
        remote_stat_acknowledgement: remote_ack(get(o, "remoteStatAcknowledgement")?)?,
    })
}

fn item(value: &Value) -> Result<ReceiptItem> {
    let o = object(value, "item")?;
    let mv = object(get(o, "metadataVerification")?, "metadataVerification")?;
    let rs = object(get(o, "renderSettings")?, "renderSettings")?;
    let opt_int = |o: &Map<String, Value>, key: &str| {
        optional(o, key, |v| {
            v.as_i64()
                .ok_or_else(|| anyhow!("{key} must be an integer"))
        })
    };
    Ok(ReceiptItem {
        source_identity: source_identity(get(o, "sourceIdentity")?)?,
        delivered_filename: string(o, "deliveredFilename")?,
        delivered_sha256: string(o, "deliveredSHA256")?,
        delivered_byte_size: int(o, "deliveredByteSize")?,
        metadata_verification: MetadataVerification {
            outcome: raw_enum(
                &VerificationOutcome::ALL,
                VerificationOutcome::raw,
                get(mv, "outcome")?,
                "verification outcome",
            )?,
            controlled_field_identifiers: strings(
                get(mv, "controlledFieldIdentifiers")?,
                "controlledFieldIdentifiers",
            )?,
            issue_identifiers: strings(get(mv, "issueIdentifiers")?, "issueIdentifiers")?,
        },
        render_settings: RenderSettings {
            format_identifier: string(rs, "formatIdentifier")?,
            color_space_identifier: string(rs, "colorSpaceIdentifier")?,
            pixel_width: int(rs, "pixelWidth")?,
            pixel_height: int(rs, "pixelHeight")?,
            bit_depth: opt_int(rs, "bitDepth")?,
            quality: opt_int(rs, "quality")?,
            maximum_output_byte_count: opt_int(rs, "maximumOutputByteCount")?,
        },
        upload_acknowledgement: upload_ack(get(o, "uploadAcknowledgement")?)?,
        remote_stat_acknowledgement: remote_ack(get(o, "remoteStatAcknowledgement")?)?,
        accepted_warning_identifiers: strings(
            get(o, "acceptedWarningIdentifiers")?,
            "acceptedWarningIdentifiers",
        )?,
        voice_memo: optional(o, "voiceMemo", voice_memo)?,
    })
}

fn item_json(i: &ReceiptItem) -> Value {
    let mut fields = i.metadata_verification.controlled_field_identifiers.clone();
    fields.sort();
    let mut render = Map::new();
    render.insert(
        "formatIdentifier".into(),
        json!(i.render_settings.format_identifier),
    );
    render.insert(
        "colorSpaceIdentifier".into(),
        json!(i.render_settings.color_space_identifier),
    );
    render.insert("pixelWidth".into(), json!(i.render_settings.pixel_width));
    render.insert("pixelHeight".into(), json!(i.render_settings.pixel_height));
    insert_optional(
        &mut render,
        "bitDepth",
        i.render_settings.bit_depth.map(|n| json!(n)),
    );
    insert_optional(
        &mut render,
        "quality",
        i.render_settings.quality.map(|n| json!(n)),
    );
    insert_optional(
        &mut render,
        "maximumOutputByteCount",
        i.render_settings
            .maximum_output_byte_count
            .map(|n| json!(n)),
    );
    let mut o = Map::new();
    o.insert(
        "sourceIdentity".into(),
        source_identity_json(&i.source_identity),
    );
    o.insert("deliveredFilename".into(), json!(i.delivered_filename));
    o.insert("deliveredSHA256".into(), json!(i.delivered_sha256));
    o.insert("deliveredByteSize".into(), json!(i.delivered_byte_size));
    o.insert(
        "metadataVerification".into(),
        json!({
            "outcome": i.metadata_verification.outcome.raw(),
            "controlledFieldIdentifiers": fields,
            "issueIdentifiers": sorted_unique(&i.metadata_verification.issue_identifiers),
        }),
    );
    o.insert("renderSettings".into(), Value::Object(render));
    o.insert(
        "uploadAcknowledgement".into(),
        upload_ack_json(&i.upload_acknowledgement),
    );
    o.insert(
        "remoteStatAcknowledgement".into(),
        remote_ack_json(&i.remote_stat_acknowledgement),
    );
    o.insert(
        "acceptedWarningIdentifiers".into(),
        json!(sorted_unique(&i.accepted_warning_identifiers)),
    );
    if let Some(m) = &i.voice_memo {
        o.insert(
            "voiceMemo".into(),
            json!({
                "sourceIdentity": source_identity_json(&m.source_identity),
                "deliveredFilename": m.delivered_filename,
                "deliveredSHA256": m.delivered_sha256,
                "deliveredByteSize": m.delivered_byte_size,
                "uploadAcknowledgement": upload_ack_json(&m.upload_acknowledgement),
                "remoteStatAcknowledgement": remote_ack_json(&m.remote_stat_acknowledgement),
            }),
        );
    }
    Value::Object(o)
}

/// Swift `String` `<` on folded names (NFC scalar order is close enough for filenames).
fn item_order(a: &ReceiptItem, b: &ReceiptItem) -> std::cmp::Ordering {
    fold_case_diacritic_width(&a.delivered_filename)
        .cmp(&fold_case_diacritic_width(&b.delivered_filename))
        .then_with(|| a.delivered_filename.cmp(&b.delivered_filename))
        .then_with(|| a.source_identity.sha256.cmp(&b.source_identity.sha256))
}

const KNOWN_KEYS: [&str; 11] = [
    "schemaVersion",
    "id",
    "batchIdentifier",
    "profileIdentifier",
    "applicationVersion",
    "startedAt",
    "completedAt",
    "destination",
    "acceptedWarningIdentifiers",
    "voiceMemoDeliveryPolicy",
    "items",
];

impl DeliveryReceipt {
    /// `init(from:)`: schema 1…3 read (and upgraded); a newer schema is an error.
    pub fn from_json(value: &Value) -> Result<Self> {
        let o = object(value, "receipt")?;
        let version = o
            .get("schemaVersion")
            .and_then(Value::as_i64)
            .filter(|v| *v > 0)
            .ok_or_else(|| anyhow!("The delivery receipt has no valid schema version."))?;
        if version > RECEIPT_SCHEMA {
            bail!(
                "This delivery receipt uses schema version {version}, newer than this app supports ({RECEIPT_SCHEMA}). It can only be opened read-only."
            );
        }
        let app = object(get(o, "applicationVersion")?, "applicationVersion")?;
        let dest = object(get(o, "destination")?, "destination")?;
        let items = get(o, "items")?
            .as_array()
            .ok_or_else(|| anyhow!("items must be a list"))?
            .iter()
            .map(item)
            .collect::<Result<Vec<_>>>()?;
        let accepted = match o.get("acceptedWarningIdentifiers") {
            Some(v) if !v.is_null() => strings(v, "acceptedWarningIdentifiers")?,
            _ => sorted_unique(
                &items
                    .iter()
                    .flat_map(|i| i.accepted_warning_identifiers.clone())
                    .collect::<Vec<_>>(),
            ),
        };
        let policy = match o.get("voiceMemoDeliveryPolicy") {
            Some(Value::String(raw)) => VoiceMemoDeliveryPolicy::from_raw(raw)
                .ok_or_else(|| anyhow!("unknown voice memo policy {raw}"))?,
            _ => VoiceMemoDeliveryPolicy::Exclude,
        };
        let transport_security = optional(dest, "transportSecurity", |v| {
            let t = object(v, "transportSecurity")?;
            let kind = string(t, "protocolKind")?;
            if !["sftp", "explicitFTPS", "ftp"].contains(&kind.as_str()) {
                bail!("unknown transport protocol {kind}");
            }
            Ok(TransportSecurity {
                protocol_kind: kind,
                verification_enabled: get(t, "verificationEnabled")?
                    .as_bool()
                    .ok_or_else(|| anyhow!("verificationEnabled must be a boolean"))?,
            })
        })?;
        let mut extra = o.clone();
        for key in KNOWN_KEYS {
            extra.remove(key);
        }
        Ok(Self {
            id: uuid_field(o, "id")?,
            batch_identifier: uuid_field(o, "batchIdentifier")?,
            profile_identifier: uuid_field(o, "profileIdentifier")?,
            marketing_version: string(app, "marketingVersion")?,
            build_number: string(app, "buildNumber")?,
            started_at: parse_date(get(o, "startedAt")?, "startedAt")?,
            completed_at: parse_date(get(o, "completedAt")?, "completedAt")?,
            destination: ReceiptDestination {
                identifier: string(dest, "identifier")?,
                path: string(dest, "path")?,
                transport_security,
            },
            accepted_warning_identifiers: accepted,
            voice_memo_delivery_policy: policy,
            items,
            extra,
        })
    }

    /// `encode(to:)`, deterministically ordered, plus unknown receipt keys.
    pub fn to_json(&self) -> Value {
        let mut o = self.extra.clone();
        let mut items = self.items.clone();
        items.sort_by(item_order);
        let mut destination = Map::new();
        destination.insert("identifier".into(), json!(self.destination.identifier));
        destination.insert("path".into(), json!(self.destination.path));
        if let Some(t) = &self.destination.transport_security {
            destination.insert(
                "transportSecurity".into(),
                json!({"protocolKind": t.protocol_kind, "verificationEnabled": t.verification_enabled}),
            );
        }
        o.insert("schemaVersion".into(), json!(RECEIPT_SCHEMA));
        o.insert("id".into(), json!(self.id));
        o.insert("batchIdentifier".into(), json!(self.batch_identifier));
        o.insert("profileIdentifier".into(), json!(self.profile_identifier));
        o.insert(
            "applicationVersion".into(),
            json!({"marketingVersion": self.marketing_version, "buildNumber": self.build_number}),
        );
        o.insert("startedAt".into(), json!(iso8601(self.started_at)));
        o.insert("completedAt".into(), json!(iso8601(self.completed_at)));
        o.insert("destination".into(), Value::Object(destination));
        o.insert(
            "acceptedWarningIdentifiers".into(),
            json!(sorted_unique(&self.accepted_warning_identifiers)),
        );
        o.insert(
            "voiceMemoDeliveryPolicy".into(),
            json!(self.voice_memo_delivery_policy.raw()),
        );
        o.insert(
            "items".into(),
            Value::Array(items.iter().map(item_json).collect()),
        );
        Value::Object(o)
    }

    pub fn list_entry(&self) -> ReceiptListEntry {
        ReceiptListEntry {
            id: self.id.clone(),
            batch_identifier: self.batch_identifier.clone(),
            profile_identifier: self.profile_identifier.clone(),
            completed_at: self.completed_at,
            destination_identifier: self.destination.identifier.clone(),
            destination_path: self.destination.path.clone(),
            item_count: self.items.len(),
            upload_acknowledged_count: self
                .items
                .iter()
                .filter(|i| i.upload_acknowledgement.status == UploadStatus::ProtocolAcknowledged)
                .count(),
            remote_size_matched_count: self
                .items
                .iter()
                .filter(|i| {
                    i.remote_stat_acknowledgement.status
                        == RemoteStatStatus::MatchesDeliveredByteSize
                })
                .count(),
            warning_count: self.accepted_warning_identifiers.len(),
        }
    }

    /// `DeliveryReceiptSummaryGenerator.summary(for:)`.
    pub fn summary(&self) -> String {
        let count = |f: &dyn Fn(&ReceiptItem) -> bool| self.items.iter().filter(|i| f(i)).count();
        let uploads =
            count(&|i| i.upload_acknowledgement.status == UploadStatus::ProtocolAcknowledged);
        let matched = count(&|i| {
            i.remote_stat_acknowledgement.status == RemoteStatStatus::MatchesDeliveredByteSize
        });
        let failures = count(&|i| i.metadata_verification.outcome == VerificationOutcome::Failed);
        let memos = count(&|i| i.voice_memo.is_some());
        let transport = self
            .destination
            .transport_security
            .as_ref()
            .map(TransportSecurity::evidence_description)
            .unwrap_or_else(|| crate::tr!("legacy receipt; not recorded").into());
        [
            crate::tr!("Delivery %@", self.batch_identifier.to_ascii_lowercase()),
            crate::tr!("Completed: %@", iso8601(self.completed_at)),
            crate::tr!("Profile: %@", self.profile_identifier.to_ascii_lowercase()),
            crate::tr!(
                "Destination: %@ %@",
                self.destination.identifier,
                self.destination.path
            ),
            crate::tr!("Transport: %@", transport),
            crate::tr!(
                "Voice memos: %@; delivered: %lld",
                self.voice_memo_delivery_policy.title(),
                memos
            ),
            crate::tr!(
                "Items: %lld; upload acknowledged: %lld; remote size matched: %lld",
                self.items.len(),
                uploads,
                matched
            ),
            crate::tr!(
                "Metadata verification failures: %lld; accepted warnings: %lld",
                failures,
                self.accepted_warning_identifiers.len()
            ),
            crate::tr!("App: %@ (%@)", self.marketing_version, self.build_number),
        ]
        .join("\n")
    }

    /// `validateForPersistence`.
    pub fn validate(&self) -> Result<()> {
        if self.started_at > self.completed_at {
            bail!(crate::tr!("The delivery completion timestamp precedes its start timestamp."));
        }
        identifier(&self.marketing_version, "application marketing version")?;
        identifier(&self.build_number, "application build number")?;
        match uuid::Uuid::parse_str(&self.destination.identifier) {
            Ok(u) if u.to_string() == self.destination.identifier => {}
            _ => bail!(crate::tr!("The destination identifier must be a canonical lowercase UUID.")),
        }
        text(&self.destination.path, "destination path", 4_096)?;
        identifiers(&self.accepted_warning_identifiers, "accepted warning")?;
        if self.items.is_empty() {
            bail!(crate::tr!("A delivery receipt must contain at least one item."));
        }
        let batch: HashSet<&String> = self.accepted_warning_identifiers.iter().collect();
        let mut names = HashSet::new();
        let (start, end) = (self.started_at, self.completed_at);
        for item in &self.items {
            item.source_identity.validate("source")?;
            delivered_filename(&item.delivered_filename)?;
            sha256(&item.delivered_sha256, "delivered SHA-256")?;
            if item.delivered_byte_size < 0 {
                bail!("The delivered byte size cannot be negative.");
            }
            let mv = &item.metadata_verification;
            let unique: HashSet<&String> = mv.controlled_field_identifiers.iter().collect();
            if unique.len() != mv.controlled_field_identifiers.len() {
                bail!(
                    "The controlled metadata field identifier is empty, too long, or contains control characters."
                );
            }
            identifiers(&mv.issue_identifiers, "metadata verification issue")?;
            let rs = &item.render_settings;
            identifier(&rs.format_identifier, "render format")?;
            identifier(&rs.color_space_identifier, "render color space")?;
            if rs.pixel_width <= 0 || rs.pixel_height <= 0 {
                bail!(crate::tr!("Rendered pixel dimensions must be positive."));
            }
            if rs.bit_depth.is_some_and(|b| b <= 0) {
                bail!(crate::tr!("Rendered bit depth must be positive."));
            }
            if rs.quality.is_some_and(|q| !(0..=100).contains(&q)) {
                bail!(crate::tr!("Rendered quality must be between 0 and 100."));
            }
            if let Some(max) = rs.maximum_output_byte_count {
                if max <= 0 {
                    bail!(crate::tr!("The recorded maximum output byte count must be greater than zero."));
                }
                if item.delivered_byte_size > max {
                    bail!(crate::tr!("The delivered output exceeds its recorded maximum byte count."));
                }
            }
            item.upload_acknowledgement.validate(start, end)?;
            item.remote_stat_acknowledgement
                .validate(item.delivered_byte_size, start, end)?;
            identifiers(&item.accepted_warning_identifiers, "accepted warning")?;
            if !item
                .accepted_warning_identifiers
                .iter()
                .all(|w| batch.contains(w))
            {
                bail!(
                    "The item accepted warning identifier is empty, too long, or contains control characters."
                );
            }
            if !names.insert(fold_case_diacritic_width(&item.delivered_filename)) {
                bail!(crate::tr!("The delivered filename appears more than once: %@", item.delivered_filename));
            }
            match &item.voice_memo {
                Some(memo) => {
                    memo.source_identity.validate("source")?;
                    delivered_filename(&memo.delivered_filename)?;
                    sha256(&memo.delivered_sha256, "delivered voice memo SHA-256")?;
                    if memo.delivered_byte_size < 0 {
                        bail!("The delivered voice memo byte size cannot be negative.");
                    }
                    memo.upload_acknowledgement.validate(start, end)?;
                    memo.remote_stat_acknowledgement.validate(
                        memo.delivered_byte_size,
                        start,
                        end,
                    )?;
                    if self.voice_memo_delivery_policy == VoiceMemoDeliveryPolicy::Exclude {
                        bail!(crate::tr!("The voice-memo receipt evidence does not match the frozen delivery policy."));
                    }
                    if !names.insert(fold_case_diacritic_width(&memo.delivered_filename)) {
                        bail!(crate::tr!("The delivered filename appears more than once: %@", memo.delivered_filename));
                    }
                }
                None if self.voice_memo_delivery_policy == VoiceMemoDeliveryPolicy::Require => {
                    bail!(crate::tr!("The voice-memo receipt evidence does not match the frozen delivery policy."));
                }
                None => {}
            }
        }
        Ok(())
    }
}

impl SourceIdentity {
    fn validate(&self, field: &str) -> Result<()> {
        sha256(&self.sha256, &format!("{field} SHA-256"))?;
        if self.byte_size < 0 {
            bail!(crate::tr!("The %@ byte size cannot be negative.", field));
        }
        Ok(())
    }
}

impl UploadAcknowledgement {
    fn validate(&self, start: DateTime<Utc>, end: DateTime<Utc>) -> Result<()> {
        let ok = match self.status {
            UploadStatus::NotAttempted => self.acknowledged_at.is_none(),
            _ => self.acknowledged_at.is_some_and(|t| start <= t && t <= end),
        };
        if !ok {
            bail!(crate::tr!("The upload acknowledgement status and timestamp are inconsistent."));
        }
        Ok(())
    }
}

impl RemoteStatAcknowledgement {
    fn validate(&self, delivered: i64, start: DateTime<Utc>, end: DateTime<Utc>) -> Result<()> {
        let in_range = self.checked_at.is_some_and(|t| start <= t && t <= end);
        let ok = match self.status {
            RemoteStatStatus::NotRequested => {
                self.checked_at.is_none() && self.observed_byte_size.is_none()
            }
            RemoteStatStatus::Unavailable | RemoteStatStatus::NotVisibleAfterUpload => {
                in_range && self.observed_byte_size.is_none()
            }
            RemoteStatStatus::MatchesDeliveredByteSize => {
                in_range && self.observed_byte_size == Some(delivered)
            }
            RemoteStatStatus::DoesNotMatchDeliveredByteSize => {
                in_range
                    && self
                        .observed_byte_size
                        .is_some_and(|n| n >= 0 && n != delivered)
            }
        };
        if !ok {
            bail!(crate::tr!("The remote-stat acknowledgement status, timestamp, and byte size are inconsistent."));
        }
        Ok(())
    }
}

fn identifier(value: &str, field: &str) -> Result<()> {
    let ok = !value.is_empty()
        && value.chars().count() <= 512
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
    if !ok {
        bail!(crate::tr!("The %@ identifier is empty, too long, or contains control characters.", field));
    }
    Ok(())
}

fn identifiers(values: &[String], field: &str) -> Result<()> {
    let unique: HashSet<&String> = values.iter().collect();
    if unique.len() != values.len() {
        bail!(crate::tr!("The %@ identifier is empty, too long, or contains control characters.", field));
    }
    values.iter().try_for_each(|v| identifier(v, field))
}

fn text(value: &str, field: &str, max: usize) -> Result<()> {
    if crate::swift_text::trim_whitespace(value).is_empty()
        || value.chars().count() > max
        || value.chars().any(crate::swift_text::is_control_character)
    {
        bail!(crate::tr!("The %@ is empty, too long, or contains control characters.", field));
    }
    Ok(())
}

fn sha256(value: &str, field: &str) -> Result<()> {
    if value.len() != 64 || !value.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
        bail!(crate::tr!("The %@ must be a lowercase 64-character SHA-256 digest.", field));
    }
    Ok(())
}

fn delivered_filename(value: &str) -> Result<()> {
    if text(value, "delivered filename", 1_024).is_err()
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
    {
        bail!(crate::tr!("The delivered filename must be a single filename, not a path: %@", value));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Repository document
// ---------------------------------------------------------------------------------------------

/// The receipts in a `DeliveryReceipts/receipts.json` document (schema 1 or 2).
pub fn parse_document(value: &Value) -> Result<Vec<DeliveryReceipt>> {
    let o = object(value, "receipt library")?;
    match o.get("schemaVersion").and_then(Value::as_i64) {
        Some(1) | Some(DOCUMENT_SCHEMA) => {}
        Some(found) if found > DOCUMENT_SCHEMA => bail!(
            "The delivery receipt library uses schema version {found}, newer than this app supports ({DOCUMENT_SCHEMA}). It can only be opened read-only."
        ),
        _ => bail!("The delivery receipt library has no valid schema version."),
    }
    get(o, "receipts")?
        .as_array()
        .ok_or_else(|| anyhow!("receipts must be a list"))?
        .iter()
        .map(DeliveryReceipt::from_json)
        .collect()
}

/// Newest first, then lowercase id (`sortedReceipts`).
pub fn sort_receipts(receipts: &mut [DeliveryReceipt]) {
    receipts.sort_by(|a, b| {
        b.completed_at
            .cmp(&a.completed_at)
            .then_with(|| a.id.to_ascii_lowercase().cmp(&b.id.to_ascii_lowercase()))
    });
}

/// `validateForPersistence` of the document: valid receipts, unique ids and batches.
pub fn validate_receipts(receipts: &[DeliveryReceipt]) -> Result<()> {
    let mut ids = HashSet::new();
    let mut batches = HashSet::new();
    for receipt in receipts {
        receipt.validate()?;
        if !ids.insert(&receipt.id) {
            bail!(crate::tr!("A delivery receipt with ID %@ already exists.", receipt.id.to_ascii_lowercase()));
        }
        if !batches.insert(&receipt.batch_identifier) {
            bail!(crate::tr!("A delivery receipt already exists for batch %@.", receipt.batch_identifier.to_ascii_lowercase()));
        }
    }
    Ok(())
}

/// `rejectNewerReceiptSchema`.
pub fn reject_newer_receipt_schema(value: &Value) -> Result<()> {
    for receipt in value
        .get("receipts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(version) = receipt.get("schemaVersion").and_then(Value::as_i64)
            && version > RECEIPT_SCHEMA
        {
            bail!(
                "This delivery receipt uses schema version {version}, newer than this app supports ({RECEIPT_SCHEMA}). It can only be opened read-only."
            );
        }
    }
    Ok(())
}

/// List entries newest-first from the shared file, for read-only callers (the MCP helper).
pub fn list_file(path: &std::path::Path) -> Result<Vec<ReceiptListEntry>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let value: Value = serde_json::from_slice(&bytes)?;
    reject_newer_receipt_schema(&value)?;
    let mut receipts = parse_document(&value)?;
    sort_receipts(&mut receipts);
    Ok(receipts.iter().map(DeliveryReceipt::list_entry).collect())
}

/// `<Application Support>/Aagedal Photo Agent/DeliveryReceipts/receipts.json`.
pub fn shared_path() -> std::path::PathBuf {
    crate::app_paths::swift_app_support_dir()
        .join("DeliveryReceipts")
        .join("receipts.json")
}
