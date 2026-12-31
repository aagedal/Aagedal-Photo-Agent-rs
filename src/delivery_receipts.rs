//! SwiftUI's `DeliveryReceiptRepository`: the shared
//! `<Application Support>/Aagedal Photo Agent/DeliveryReceipts/receipts.json` document, written
//! with the same atomic-store discipline, retention policy and deterministic ordering.
//!
//! Rust's own `delivery_receipts.json` recorded plan snapshots without hashes, sizes or render
//! facts, so its entries cannot become SwiftUI receipts without inventing evidence. The one-time
//! migration retires that file to `delivery_receipts.json.pre-swift-compat` and imports nothing.

// `record` is the write path for a staged, verified delivery (SwiftUI's
// `DeliveryWorkflowCoordinator`), which this app does not run yet; reads are live.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Result, bail};
use chrono::{DateTime, Days, Local, Utc};
use serde_json::{Value, json};

use crate::atomic_json_store::{AtomicJsonStore, AtomicLoad, AtomicSource};
use crate::delivery_receipt::{
    DOCUMENT_SCHEMA, DeliveryReceipt, ReceiptListEntry, parse_document,
    reject_newer_receipt_schema, sort_receipts, validate_receipts,
};

const MIGRATION_ID: &str = "delivery-receipts-swift-v2";
const LEGACY_FILE: &str = "delivery_receipts.json";

/// `DeliveryReceiptRetentionPolicy()` defaults.
pub const MAXIMUM_RECEIPT_COUNT: usize = 250;
pub const MAXIMUM_AGE_DAYS: u64 = 365;

/// The repository actor's exclusive access, per process.
static ACCESS: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub struct DeliveryReceiptStore {
    pub path: PathBuf,
    legacy_path: PathBuf,
    state_dir: PathBuf,
}

fn validate_document(value: &Value) -> Result<()> {
    validate_receipts(&parse_document(value)?)
}

fn document_json(receipts: &[DeliveryReceipt]) -> Value {
    let mut sorted = receipts.to_vec();
    sort_receipts(&mut sorted);
    json!({
        "schemaVersion": DOCUMENT_SCHEMA,
        "receipts": sorted.iter().map(DeliveryReceipt::to_json).collect::<Vec<_>>(),
    })
}

fn retained(mut receipts: Vec<DeliveryReceipt>, now: DateTime<Utc>) -> Vec<DeliveryReceipt> {
    if let Some(cutoff) = now
        .with_timezone(&Local)
        .checked_sub_days(Days::new(MAXIMUM_AGE_DAYS))
    {
        let cutoff = cutoff.with_timezone(&Utc);
        receipts.retain(|r| r.completed_at >= cutoff);
    }
    sort_receipts(&mut receipts);
    receipts.truncate(MAXIMUM_RECEIPT_COUNT);
    receipts
}

impl DeliveryReceiptStore {
    pub fn shared() -> Self {
        let state_dir = crate::app_paths::rust_state_dir();
        Self {
            path: crate::delivery_receipt::shared_path(),
            legacy_path: state_dir.join(LEGACY_FILE),
            state_dir,
        }
    }

    /// A store rooted at `dir` (tests and staged-delivery tests).
    pub fn in_dir(dir: &std::path::Path) -> Self {
        Self {
            path: dir.join("DeliveryReceipts").join("receipts.json"),
            legacy_path: dir.join("rust-state").join(LEGACY_FILE),
            state_dir: dir.join("rust-state"),
        }
    }

    fn store(&self) -> AtomicJsonStore {
        AtomicJsonStore::new(&self.path, DOCUMENT_SCHEMA)
            .with_checks(validate_document, Some(reject_newer_receipt_schema))
    }

    fn load(&self) -> Result<Vec<DeliveryReceipt>> {
        match self.store().load()? {
            AtomicLoad::Missing => Ok(Vec::new()),
            AtomicLoad::NewerSchema { schema_version, .. } => bail!(
                "The delivery receipt library uses schema version {schema_version}, newer than this app supports ({DOCUMENT_SCHEMA}). It can only be opened read-only."
            ),
            AtomicLoad::Document { value, source } => {
                let receipts = parse_document(&value)?;
                let migrated =
                    value.get("schemaVersion").and_then(Value::as_i64) != Some(DOCUMENT_SCHEMA);
                if migrated && source == AtomicSource::Primary {
                    self.save(&receipts)?;
                }
                Ok(receipts)
            }
        }
    }

    fn save(&self, receipts: &[DeliveryReceipt]) -> Result<()> {
        self.store().save(&document_json(receipts))
    }

    /// `record(_:now:)`: validates, refuses a duplicate receipt or batch, applies retention.
    pub fn record(&self, receipt: &DeliveryReceipt, now: DateTime<Utc>) -> Result<()> {
        self.migrate_legacy_once();
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        receipt.validate()?;
        let mut receipts = self.load()?;
        if receipts.iter().any(|r| r.id == receipt.id) {
            bail!(
                "A delivery receipt with ID {} already exists.",
                receipt.id.to_ascii_lowercase()
            );
        }
        if receipts
            .iter()
            .any(|r| r.batch_identifier == receipt.batch_identifier)
        {
            bail!(
                "A delivery receipt already exists for batch {}.",
                receipt.batch_identifier.to_ascii_lowercase()
            );
        }
        receipts.push(receipt.clone());
        self.save(&retained(receipts, now))
    }

    /// Compact entries, newest first. Reads never apply retention.
    pub fn list(&self) -> Result<Vec<ReceiptListEntry>> {
        self.migrate_legacy_once();
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        let mut receipts = self.load()?;
        sort_receipts(&mut receipts);
        Ok(receipts.iter().map(DeliveryReceipt::list_entry).collect())
    }

    /// `receiptForBatch`: the receipt recorded for a staging batch, if any.
    pub fn receipt_for_batch(&self, batch_identifier: &str) -> Result<Option<DeliveryReceipt>> {
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        Ok(self
            .load()?
            .into_iter()
            .find(|r| r.batch_identifier.eq_ignore_ascii_case(batch_identifier)))
    }

    pub fn read(&self, id: &str) -> Result<DeliveryReceipt> {
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        self.load()?
            .into_iter()
            .find(|r| r.id.eq_ignore_ascii_case(id))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "No delivery receipt exists with ID {}.",
                    id.to_ascii_lowercase()
                )
            })
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        let mut receipts = self.load()?;
        let before = receipts.len();
        receipts.retain(|r| !r.id.eq_ignore_ascii_case(id));
        if receipts.len() == before {
            bail!(
                "No delivery receipt exists with ID {}.",
                id.to_ascii_lowercase()
            );
        }
        self.save(&receipts)
    }

    /// `enforceRetention(now:)`: returns how many receipts were removed.
    pub fn enforce_retention(&self, now: DateTime<Utc>) -> Result<usize> {
        let _access = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
        let receipts = self.load()?;
        let before = receipts.len();
        let kept = retained(receipts, now);
        let removed = before - kept.len();
        if removed > 0 {
            self.save(&kept)?;
        }
        Ok(removed)
    }

    /// Retires Rust's evidence-free `delivery_receipts.json` once (nothing to import).
    pub fn migrate_legacy_once(&self) {
        if crate::compat_migrations::is_done_in(&self.state_dir, MIGRATION_ID) {
            return;
        }
        match crate::compat_migrations::retire_legacy_file(&self.legacy_path) {
            Ok(backup) => {
                let note = match backup {
                    Some(path) => format!(
                        "Rust plan snapshots lack hashes, sizes and render facts; kept at {} and not imported",
                        path.display()
                    ),
                    None => String::new(),
                };
                if let Err(err) =
                    crate::compat_migrations::mark_done_in(&self.state_dir, MIGRATION_ID, 0, &note)
                {
                    eprintln!("[compat] could not record migration {MIGRATION_ID}: {err}");
                }
            }
            Err(err) => eprintln!(
                "[compat] migration {MIGRATION_ID} failed (will retry next launch): {err}"
            ),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::delivery_receipt::*;
    use chrono::TimeZone;

    pub(crate) fn date(seconds: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(seconds, 0).unwrap()
    }

    const NOW: i64 = 1_798_675_200; // 2026-12-31T00:00:00Z

    pub(crate) fn sample(id: u8, completed: i64) -> DeliveryReceipt {
        let uuid = |n: u8| format!("{n:08X}-0000-4000-8000-000000000000");
        let ack = UploadAcknowledgement {
            status: UploadStatus::ProtocolAcknowledged,
            acknowledged_at: Some(date(completed - 1)),
        };
        DeliveryReceipt {
            id: uuid(id),
            batch_identifier: uuid(id.wrapping_add(100)),
            profile_identifier: uuid(200),
            marketing_version: "1.0".into(),
            build_number: "1".into(),
            started_at: date(completed - 60),
            completed_at: date(completed),
            destination: ReceiptDestination {
                identifier: "0a0b0c0d-0000-4000-8000-000000000000".into(),
                path: "/incoming/photos".into(),
                transport_security: Some(TransportSecurity {
                    protocol_kind: "sftp".into(),
                    verification_enabled: true,
                }),
            },
            accepted_warning_identifiers: vec!["missingCredit".into()],
            voice_memo_delivery_policy: VoiceMemoDeliveryPolicy::Exclude,
            items: vec![
                ReceiptItem {
                    source_identity: SourceIdentity {
                        sha256: "b".repeat(64),
                        byte_size: 2_000,
                    },
                    delivered_filename: "Zulu.jpg".into(),
                    delivered_sha256: "c".repeat(64),
                    delivered_byte_size: 900,
                    metadata_verification: MetadataVerification {
                        outcome: VerificationOutcome::Verified,
                        controlled_field_identifiers: vec!["headline".into(), "creator".into()],
                        issue_identifiers: vec![],
                    },
                    render_settings: RenderSettings {
                        format_identifier: "jpeg".into(),
                        color_space_identifier: "sRGB".into(),
                        pixel_width: 3_000,
                        pixel_height: 2_000,
                        bit_depth: Some(8),
                        quality: Some(85),
                        maximum_output_byte_count: None,
                    },
                    upload_acknowledgement: ack.clone(),
                    remote_stat_acknowledgement: RemoteStatAcknowledgement::not_requested(),
                    accepted_warning_identifiers: vec!["missingCredit".into()],
                    voice_memo: None,
                },
                ReceiptItem {
                    source_identity: SourceIdentity {
                        sha256: "a".repeat(64),
                        byte_size: 1_000,
                    },
                    delivered_filename: "alpha.jpg".into(),
                    delivered_sha256: "d".repeat(64),
                    delivered_byte_size: 500,
                    metadata_verification: MetadataVerification {
                        outcome: VerificationOutcome::Failed,
                        controlled_field_identifiers: vec![],
                        issue_identifiers: vec!["headlineMismatch".into()],
                    },
                    render_settings: RenderSettings {
                        format_identifier: "jpeg".into(),
                        color_space_identifier: "sRGB".into(),
                        pixel_width: 1_500,
                        pixel_height: 1_000,
                        bit_depth: None,
                        quality: None,
                        maximum_output_byte_count: Some(500),
                    },
                    upload_acknowledgement: ack,
                    remote_stat_acknowledgement: RemoteStatAcknowledgement {
                        status: RemoteStatStatus::MatchesDeliveredByteSize,
                        checked_at: Some(date(completed)),
                        observed_byte_size: Some(500),
                    },
                    accepted_warning_identifiers: vec![],
                    voice_memo: None,
                },
            ],
            extra: Default::default(),
        }
    }

    struct Temp(PathBuf);

    impl Temp {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp() -> Temp {
        let dir = std::env::temp_dir().join(format!("apa-receipts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    #[test]
    fn records_lists_and_round_trips_unknown_keys() {
        let dir = temp();
        let store = DeliveryReceiptStore::in_dir(dir.path());
        let mut receipt = sample(1, NOW - 100);
        receipt
            .extra
            .insert("futureField".into(), json!({"kept": true}));
        store.record(&receipt, date(NOW)).unwrap();

        let text = std::fs::read_to_string(&store.path).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["schemaVersion"], 2);
        let stored = &value["receipts"][0];
        assert_eq!(stored["schemaVersion"], 3);
        assert_eq!(stored["futureField"], json!({"kept": true}));
        // Items sort by folded delivered name; identifier lists are sorted.
        assert_eq!(stored["items"][0]["deliveredFilename"], "alpha.jpg");
        assert_eq!(
            stored["items"][1]["metadataVerification"]["controlledFieldIdentifiers"],
            json!(["creator", "headline"])
        );
        assert_eq!(stored["completedAt"], iso8601(date(NOW - 100)));
        assert!(
            stored["items"][0]["remoteStatAcknowledgement"]
                .get("checkedAt")
                .is_some()
        );
        assert!(
            stored["items"][1]["remoteStatAcknowledgement"]
                .get("checkedAt")
                .is_none()
        );

        let read = store.read(&receipt.id.to_ascii_lowercase()).unwrap();
        assert_eq!(read.extra["futureField"], json!({"kept": true}));
        assert_eq!(read.to_json(), *stored);

        let entries = store.list().unwrap();
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.item_count, 2);
        assert_eq!(entry.upload_acknowledged_count, 2);
        assert_eq!(entry.remote_size_matched_count, 1);
        assert_eq!(entry.warning_count, 1);
        assert_eq!(
            entry.to_json()["id"],
            "00000001-0000-4000-8000-000000000000"
        );
    }

    #[test]
    fn rejects_duplicates_and_applies_retention() {
        let dir = temp();
        let store = DeliveryReceiptStore::in_dir(dir.path());
        store.record(&sample(1, NOW - 10), date(NOW)).unwrap();
        let err = store.record(&sample(1, NOW - 5), date(NOW)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "A delivery receipt with ID 00000001-0000-4000-8000-000000000000 already exists."
        );
        let mut same_batch = sample(2, NOW - 5);
        same_batch.batch_identifier = sample(1, 0).batch_identifier;
        assert!(
            store
                .record(&same_batch, date(NOW))
                .unwrap_err()
                .to_string()
                .contains("for batch")
        );

        // A receipt older than 365 days is dropped when the next one is recorded.
        let old = sample(3, NOW - 400 * 86_400);
        let mut receipts = store.load().unwrap();
        receipts.push(old);
        store.save(&receipts).unwrap();
        assert_eq!(
            store.list().unwrap().len(),
            2,
            "reads never apply retention"
        );
        store.record(&sample(4, NOW - 1), date(NOW)).unwrap();
        let ids: Vec<_> = store.list().unwrap().into_iter().map(|e| e.id).collect();
        assert_eq!(
            ids,
            [
                "00000004-0000-4000-8000-000000000000",
                "00000001-0000-4000-8000-000000000000"
            ]
        );
        assert_eq!(
            store.enforce_retention(date(NOW + 400 * 86_400)).unwrap(),
            2
        );

        store.record(&sample(5, NOW), date(NOW)).unwrap();
        store
            .delete("00000005-0000-4000-8000-000000000000")
            .unwrap();
        assert!(store.list().unwrap().is_empty());
        assert!(
            store
                .delete("00000005-0000-4000-8000-000000000000")
                .is_err()
        );
    }

    #[test]
    fn validation_mirrors_swiftui() {
        let good = sample(1, NOW);
        good.validate().unwrap();
        let check = |change: &dyn Fn(&mut DeliveryReceipt), message: &str| {
            let mut receipt = good.clone();
            change(&mut receipt);
            let err = receipt.validate().unwrap_err().to_string();
            assert!(err.contains(message), "{err} should contain {message}");
        };
        check(&|r| r.items.clear(), "at least one item");
        check(&|r| r.started_at = date(NOW + 1), "precedes its start");
        check(
            &|r| r.destination.identifier = r.destination.identifier.to_uppercase(),
            "lowercase UUID",
        );
        check(
            &|r| r.items[0].delivered_filename = "a/b.jpg".into(),
            "not a path",
        );
        check(
            &|r| r.items[1].delivered_filename = "ZULU.jpg".into(),
            "more than once",
        );
        check(&|r| r.items[0].delivered_sha256 = "C".repeat(64), "SHA-256");
        check(
            &|r| r.items[1].delivered_byte_size = 501,
            "exceeds its recorded maximum",
        );
        check(
            &|r| r.items[0].upload_acknowledgement.acknowledged_at = Some(date(NOW + 5)),
            "upload acknowledgement",
        );
        check(
            &|r| r.items[1].remote_stat_acknowledgement.observed_byte_size = Some(400),
            "remote-stat acknowledgement",
        );
        check(
            &|r| r.items[0].accepted_warning_identifiers = vec!["other".into()],
            "item accepted warning",
        );
        check(
            &|r| r.voice_memo_delivery_policy = VoiceMemoDeliveryPolicy::Require,
            "voice-memo receipt evidence",
        );
        check(
            &|r| r.items[0].render_settings.quality = Some(101),
            "between 0 and 100",
        );
    }

    #[test]
    fn schema_one_documents_migrate_and_newer_receipts_are_read_only() {
        let dir = temp();
        let store = DeliveryReceiptStore::in_dir(dir.path());
        std::fs::create_dir_all(store.path.parent().unwrap()).unwrap();
        // A v1 library holding a schema-2 receipt without the batch warning list.
        let mut receipt = sample(1, NOW).to_json();
        receipt["schemaVersion"] = json!(2);
        receipt
            .as_object_mut()
            .unwrap()
            .remove("acceptedWarningIdentifiers");
        receipt
            .as_object_mut()
            .unwrap()
            .remove("voiceMemoDeliveryPolicy");
        let v1 = json!({"schemaVersion": 1, "receipts": [receipt]});
        std::fs::write(&store.path, serde_json::to_vec(&v1).unwrap()).unwrap();

        let entries = store.list().unwrap();
        assert_eq!(
            entries[0].warning_count, 1,
            "warnings default to the item union"
        );
        let written: Value = serde_json::from_slice(&std::fs::read(&store.path).unwrap()).unwrap();
        assert_eq!(written["schemaVersion"], 2);
        assert_eq!(written["receipts"][0]["schemaVersion"], 3);
        assert_eq!(written["receipts"][0]["voiceMemoDeliveryPolicy"], "exclude");

        let mut newer = written.clone();
        newer["receipts"][0]["schemaVersion"] = json!(4);
        std::fs::write(&store.path, serde_json::to_vec(&newer).unwrap()).unwrap();
        let before = std::fs::read(&store.path).unwrap();
        assert!(store.list().unwrap_err().to_string().contains("read-only"));
        assert!(store.record(&sample(2, NOW), date(NOW)).is_err());
        assert_eq!(
            std::fs::read(&store.path).unwrap(),
            before,
            "never written over"
        );
        assert!(
            list_file(&store.path)
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
    }

    #[test]
    fn legacy_rust_receipts_are_retired_once() {
        let dir = temp();
        let store = DeliveryReceiptStore::in_dir(dir.path());
        std::fs::create_dir_all(store.legacy_path.parent().unwrap()).unwrap();
        std::fs::write(
            &store.legacy_path,
            br#"[{"profile_name":"TV 2","assets":[]}]"#,
        )
        .unwrap();
        assert!(store.list().unwrap().is_empty());
        assert!(!store.legacy_path.exists());
        let backup = dir
            .path()
            .join("rust-state")
            .join("delivery_receipts.json.pre-swift-compat");
        assert!(backup.exists());
        assert!(crate::compat_migrations::is_done_in(
            &store.state_dir,
            MIGRATION_ID
        ));
        // A file that reappears later is left alone.
        std::fs::write(&store.legacy_path, b"[]").unwrap();
        store.list().unwrap();
        assert!(store.legacy_path.exists());
    }

    #[test]
    fn summary_matches_swiftui_lines() {
        let mut receipt = sample(1, NOW);
        assert_eq!(
            receipt.summary(),
            "Delivery 00000065-0000-4000-8000-000000000000\n\
             Completed: 2026-12-31T00:00:00Z\n\
             Profile: 000000c8-0000-4000-8000-000000000000\n\
             Destination: 0a0b0c0d-0000-4000-8000-000000000000 /incoming/photos\n\
             Transport: SFTP · verification on\n\
             Voice memos: Exclude voice memos; delivered: 0\n\
             Items: 2; upload acknowledged: 2; remote size matched: 1\n\
             Metadata verification failures: 1; accepted warnings: 1\n\
             App: 1.0 (1)"
        );
        receipt.destination.transport_security = None;
        assert!(
            receipt
                .summary()
                .contains("Transport: legacy receipt; not recorded")
        );
    }
}
