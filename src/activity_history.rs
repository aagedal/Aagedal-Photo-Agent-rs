//! SwiftUI's persisted Activity history (`ActivityHistoryStore` in Models/ActivityHistory.swift):
//! the last 50 imports, uploads, face scans, transcriptions and Auto Draft runs, each with its
//! per-file results. It is JSON `Data` under the shared defaults key `activityHistory`, so the
//! Activity popover shows what SwiftUI recorded.
//!
//! Entries are decoded leniently: an entry this build can't read is skipped, and fields added by
//! a newer SwiftUI are ignored. This app only reads the list, and writes it only to clear it
//! (SwiftUI's "Clear History…").

use serde::Deserialize;
use std::path::PathBuf;

/// SwiftUI `UserDefaultsKeys.activityHistory`.
pub const DEFAULTS_KEY: &str = "activityHistory";

/// Seconds between the Unix epoch and Foundation's reference date (2001-01-01), the default
/// `JSONEncoder` date encoding.
const REFERENCE_DATE_UNIX: f64 = 978_307_200.0;

/// SwiftUI `ActivityKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityKind {
    ImportJob,
    Upload,
    FaceScan,
    Transcription,
    AutoDraft,
}

/// SwiftUI `ActivityVerification`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityVerification {
    Verified,
    Failed,
    NotApplicable,
}

/// SwiftUI `ActivityFileRecord`: one file's outcome.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityFileRecord {
    pub file_name: String,
    #[serde(default)]
    pub destination: String,
    pub succeeded: bool,
    pub verification: ActivityVerification,
    #[serde(default)]
    pub status_detail: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActivityImportResultCounts {
    pub replaced: i64,
    pub backup_replaced: i64,
    pub skipped: i64,
    pub renamed: i64,
    pub backup_failed: i64,
    pub metadata_failed: i64,
}

/// SwiftUI `DeliveryTransportSecurity`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryTransportSecurity {
    pub protocol_kind: String,
    pub verification_enabled: bool,
}

impl DeliveryTransportSecurity {
    pub fn is_insecure(&self) -> bool {
        self.protocol_kind == "ftp" || !self.verification_enabled
    }

    pub fn badge_title(&self) -> String {
        if self.protocol_kind == "ftp" {
            return tr!("Insecure FTP").to_string();
        }
        if !self.verification_enabled {
            return tr!("Verification off").to_string();
        }
        match self.protocol_kind.as_str() {
            "sftp" => "SFTP".to_string(),
            "explicitFTPS" => "FTPS".to_string(),
            other => other.to_uppercase(),
        }
    }
}

/// SwiftUI `ActivityEntry`: one finished operation.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEntry {
    pub id: String,
    pub kind: ActivityKind,
    /// Seconds since 2001-01-01 (Foundation's reference date).
    pub date: f64,
    #[serde(default)]
    pub title: Option<String>,
    pub success_count: i64,
    pub total_count: i64,
    #[serde(default)]
    pub verification_failures: i64,
    #[serde(default)]
    pub verification_enabled: bool,
    #[serde(default)]
    pub was_cancelled: bool,
    #[serde(default)]
    pub import_result_counts: Option<ActivityImportResultCounts>,
    #[serde(default)]
    pub delivery_transport_security: Option<DeliveryTransportSecurity>,
    #[serde(default)]
    pub persistence_error: Option<String>,
    #[serde(default)]
    pub files: Vec<ActivityFileRecord>,
    #[serde(default)]
    pub omitted_successful_file_count: Option<i64>,
    #[serde(default)]
    pub imported_folders: Option<Vec<String>>,
}

impl ActivityEntry {
    /// When the operation finished, in local time.
    pub fn local_date(&self) -> Option<chrono::DateTime<chrono::Local>> {
        let unix = self.date + REFERENCE_DATE_UNIX;
        let secs = unix.floor() as i64;
        let nanos = ((unix - unix.floor()) * 1e9) as u32;
        chrono::DateTime::from_timestamp(secs, nanos).map(|d| d.with_timezone(&chrono::Local))
    }

    fn skipped(&self) -> i64 {
        self.import_result_counts.as_ref().map_or(0, |c| c.skipped)
    }

    fn backup_failures(&self) -> i64 {
        self.import_result_counts.as_ref().map_or(0, |c| c.backup_failed)
    }

    fn metadata_failures(&self) -> i64 {
        self.import_result_counts.as_ref().map_or(0, |c| c.metadata_failed)
    }

    /// SwiftUI `failureCount`: attempted but not completed (skipped files are not failures).
    pub fn failure_count(&self) -> i64 {
        (self.total_count - self.success_count - self.skipped()).max(0)
    }

    /// SwiftUI `summary`, word for word.
    pub fn summary(&self) -> String {
        let (s, t) = (self.success_count, self.total_count);
        if self.was_cancelled {
            let one = t == 1;
            let base = match (self.kind, one) {
                (ActivityKind::ImportJob, true) => tr!("Import cancelled — %lld of %lld file", s, t),
                (ActivityKind::ImportJob, false) => tr!("Import cancelled — %lld of %lld files", s, t),
                (ActivityKind::Upload, true) => tr!("Upload cancelled — %lld of %lld file", s, t),
                (ActivityKind::Upload, false) => tr!("Upload cancelled — %lld of %lld files", s, t),
                (ActivityKind::FaceScan, true) => tr!("Face scan cancelled — %lld of %lld photo", s, t),
                (ActivityKind::FaceScan, false) => tr!("Face scan cancelled — %lld of %lld photos", s, t),
                (ActivityKind::Transcription, true) => {
                    tr!("Transcription cancelled — %lld of %lld photo", s, t)
                }
                (ActivityKind::Transcription, false) => {
                    tr!("Transcription cancelled — %lld of %lld photos", s, t)
                }
                (ActivityKind::AutoDraft, true) => tr!("Auto Draft cancelled — %lld of %lld photo", s, t),
                (ActivityKind::AutoDraft, false) => tr!("Auto Draft cancelled — %lld of %lld photos", s, t),
            };
            if self.persistence_error.is_none() {
                return base;
            }
            return tr!("%@ (save failed)", base);
        }
        let one = s == 1;
        let failures = self.failure_count();
        let with_verification = self.kind == ActivityKind::ImportJob
            && self.verification_enabled
            && self.verification_failures == 0
            && failures == 0
            && self.backup_failures() == 0;
        let mut line = match (self.kind, one) {
            (ActivityKind::Transcription, true) => tr!("Transcription of %lld voice memo completed", s),
            (ActivityKind::Transcription, false) => tr!("Transcription of %lld voice memos completed", s),
            (ActivityKind::FaceScan, true) => tr!("Face scan of %lld photo completed", s),
            (ActivityKind::FaceScan, false) => tr!("Face scan of %lld photos completed", s),
            (ActivityKind::AutoDraft, true) => tr!("Auto Draft of %lld photo completed", s),
            (ActivityKind::AutoDraft, false) => tr!("Auto Draft of %lld photos completed", s),
            (ActivityKind::Upload, true) => tr!("Upload of %lld file completed", s),
            (ActivityKind::Upload, false) => tr!("Upload of %lld files completed", s),
            (ActivityKind::ImportJob, true) if with_verification => {
                tr!("Import of %lld file completed with copy verification", s)
            }
            (ActivityKind::ImportJob, false) if with_verification => {
                tr!("Import of %lld files completed with copy verification", s)
            }
            (ActivityKind::ImportJob, true) => tr!("Import of %lld file completed", s),
            (ActivityKind::ImportJob, false) => tr!("Import of %lld files completed", s),
        };
        let mut problems = Vec::new();
        if self.skipped() > 0 {
            problems.push(tr!("%lld skipped", self.skipped()));
        }
        // A verification failure is also a failed file; name it once, as a verification issue.
        let other = (failures - self.verification_failures).max(0);
        if other > 0 {
            problems.push(tr!("%lld failed", other));
        }
        if self.verification_failures > 0 {
            let v = self.verification_failures;
            problems.push(if v == 1 {
                tr!("%lld verification issue", v)
            } else {
                tr!("%lld verification issues", v)
            });
        }
        if self.backup_failures() > 0 {
            problems.push(tr!("backup failed for %lld", self.backup_failures()));
        }
        if self.metadata_failures() > 0 {
            problems.push(tr!("metadata failed for %lld", self.metadata_failures()));
        }
        if self.persistence_error.is_some() {
            problems.push(
                if self.kind == ActivityKind::ImportJob { tr!("stopped early") } else { tr!("save failed") }
                    .to_string(),
            );
        }
        if !problems.is_empty() {
            line = tr!("%@ (%@)", line, problems.join(tr!(", ")));
        }
        line
    }

    /// SwiftUI `isClean`.
    pub fn is_clean(&self) -> bool {
        !self.was_cancelled
            && self.failure_count() == 0
            && self.verification_failures == 0
            && self.persistence_error.is_none()
            && self.backup_failures() == 0
            && self.metadata_failures() == 0
    }

    /// SwiftUI `resolvedImportedFolderURLs`: an import's destination folders, else the unique
    /// destinations of its successful files.
    pub fn imported_folders(&self) -> Vec<PathBuf> {
        if self.kind != ActivityKind::ImportJob {
            return Vec::new();
        }
        if let Some(folders) = self.imported_folders.as_ref().filter(|f| !f.is_empty()) {
            return folders.iter().map(PathBuf::from).collect();
        }
        let mut out: Vec<PathBuf> = Vec::new();
        for record in self.files.iter().filter(|r| r.succeeded && !r.destination.is_empty()) {
            let path = PathBuf::from(&record.destination);
            if !out.contains(&path) {
                out.push(path);
            }
        }
        out
    }
}

/// SwiftUI `ActivityHistoryView.Filter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivityFilter {
    #[default]
    All,
    Imports,
    Uploads,
    FaceScans,
    AutoDrafts,
    Transcriptions,
}

impl ActivityFilter {
    pub const ALL: [Self; 6] =
        [Self::All, Self::Imports, Self::Uploads, Self::FaceScans, Self::AutoDrafts, Self::Transcriptions];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Imports => "Imports",
            Self::Uploads => "Uploads",
            Self::FaceScans => "Face Scans",
            Self::AutoDrafts => "Auto Draft",
            Self::Transcriptions => "Transcriptions",
        }
    }

    pub fn matches(self, kind: ActivityKind) -> bool {
        match self {
            Self::All => true,
            Self::Imports => kind == ActivityKind::ImportJob,
            Self::Uploads => kind == ActivityKind::Upload,
            Self::FaceScans => kind == ActivityKind::FaceScan,
            Self::AutoDrafts => kind == ActivityKind::AutoDraft,
            Self::Transcriptions => kind == ActivityKind::Transcription,
        }
    }
}

/// Decodes SwiftUI's history list, skipping entries that don't decode.
pub fn decode(bytes: &[u8]) -> Vec<ActivityEntry> {
    let Ok(values) = serde_json::from_slice::<Vec<serde_json::Value>>(bytes) else {
        return Vec::new();
    };
    values.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect()
}

/// SwiftUI's history, newest first.
pub fn load() -> Vec<ActivityEntry> {
    crate::swift_defaults::shared().data(DEFAULTS_KEY).map(|b| decode(&b)).unwrap_or_default()
}

/// SwiftUI's "Clear History": an empty list.
pub fn clear() -> anyhow::Result<()> {
    crate::swift_defaults::shared().set_json(DEFAULTS_KEY, &Vec::<serde_json::Value>::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"[
      {"id":"6F9619FF-8B86-D011-B42D-00C04FC964FF","kind":"importJob","date":788918400,
       "title":"Match day","successCount":3,"totalCount":5,"verificationFailures":1,
       "verificationEnabled":true,"wasCancelled":false,
       "importResultCounts":{"replaced":0,"backupReplaced":0,"skipped":1,"renamed":0},
       "files":[{"id":"A","fileName":"IMG_1.CR3","destination":"/tmp/Shoot","succeeded":true,"verification":"verified"},
                {"id":"B","fileName":"IMG_2.CR3","destination":"/tmp/Shoot","succeeded":false,"verification":"failed","statusDetail":"Checksum mismatch"}],
       "futureField":{"x":1}},
      {"id":"x","kind":"somethingNew","date":0,"successCount":1,"totalCount":1,"files":[]},
      {"id":"C","kind":"upload","date":788918500,"title":"Agency","successCount":2,"totalCount":2,
       "deliveryTransportSecurity":{"protocolKind":"ftp","verificationEnabled":true},"files":[]},
      {"id":"D","kind":"faceScan","date":788918600,"successCount":4,"totalCount":9,"wasCancelled":true,"files":[]}
    ]"#;

    #[test]
    fn decodes_swiftui_history_and_skips_unknown_kinds() {
        let entries = decode(FIXTURE.as_bytes());
        assert_eq!(entries.len(), 3);
        let import = &entries[0];
        assert_eq!(import.kind, ActivityKind::ImportJob);
        assert_eq!(import.files[1].status_detail.as_deref(), Some("Checksum mismatch"));
        assert_eq!(import.imported_folders(), [PathBuf::from("/tmp/Shoot")]);
        // 2026-01-01T00:00:00Z
        assert_eq!(import.local_date().unwrap().timestamp(), 1_767_225_600);
        assert!(decode(b"not json").is_empty());
    }

    #[test]
    fn summaries_match_swiftui_wording() {
        let entries = decode(FIXTURE.as_bytes());
        assert_eq!(entries[0].summary(), "Import of 3 files completed (1 skipped, 1 verification issue)");
        assert!(!entries[0].is_clean());
        assert_eq!(entries[1].summary(), "Upload of 2 files completed");
        assert!(entries[1].is_clean());
        assert_eq!(entries[1].delivery_transport_security.as_ref().unwrap().badge_title(), "Insecure FTP");
        assert_eq!(entries[2].summary(), "Face scan cancelled — 4 of 9 photos");
        assert!(ActivityFilter::FaceScans.matches(ActivityKind::FaceScan));
        assert!(!ActivityFilter::Uploads.matches(ActivityKind::FaceScan));
    }
}
