//! Cross-device Preferences, Templates, Teams, Keywords & Shortcuts synchronization.
//!
//! Uses a portable folder-based sync store (works seamlessly with iCloud Drive on macOS,
//! Dropbox, Syncthing, Nextcloud, or any shared drive) with SHA-256 stamped atomic JSON
//! envelopes and deterministic conflict resolution (`NewestWins`, `LocalWins`, `RemoteWins`,
//! or `KeepBoth`).

use crate::ingest::sha256_file;
use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncConflictPolicy {
    #[default]
    NewestWins,
    LocalWins,
    RemoteWins,
    KeepBoth,
}

impl SyncConflictPolicy {
    pub const ALL: [Self; 4] = [
        Self::NewestWins,
        Self::LocalWins,
        Self::RemoteWins,
        Self::KeepBoth,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NewestWins => "Newest Wins",
            Self::LocalWins => "Local Wins",
            Self::RemoteWins => "Remote Wins",
            Self::KeepBoth => "Keep Both (Conflict Copy)",
        }
    }
}

/// Persisted cross-device sync configuration (`device_sync.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSyncSettings {
    pub enabled: bool,
    pub sync_folder: String,
    pub device_id: String,
    pub device_name: String,
    pub conflict_policy: SyncConflictPolicy,
    pub sync_preferences: bool,
    pub sync_templates: bool,
    pub sync_teams: bool,
    pub sync_keywords: bool,
    pub sync_shortcuts: bool,
    pub sync_ai_transcription: bool,
    pub last_sync_utc: Option<String>,
}

impl Default for DeviceSyncSettings {
    fn default() -> Self {
        let host = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_else(|_| "workstation".to_string());
        Self {
            enabled: false,
            sync_folder: default_sync_folder_suggestion()
                .to_string_lossy()
                .to_string(),
            device_id: format!("dev-{:x}", Utc::now().timestamp_millis()),
            device_name: host,
            conflict_policy: SyncConflictPolicy::NewestWins,
            sync_preferences: true,
            sync_templates: true,
            sync_teams: true,
            sync_keywords: true,
            sync_shortcuts: true,
            sync_ai_transcription: true,
            last_sync_utc: None,
        }
    }
}

pub fn default_sync_folder_suggestion() -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        let icloud = home
            .join("Library")
            .join("Mobile Documents")
            .join("com~apple~CloudDocs");
        if icloud.is_dir() {
            return icloud.join("AagedalPhotoAgentSync");
        }
    }
    dirs::document_dir()
        .unwrap_or_else(app_config_dir)
        .join("AagedalPhotoAgentSync")
}

pub fn device_sync_settings_path() -> PathBuf {
    app_config_dir().join("device_sync.json")
}

pub fn load_device_sync_settings() -> DeviceSyncSettings {
    std::fs::read_to_string(device_sync_settings_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_device_sync_settings(settings: &DeviceSyncSettings) -> Result<()> {
    let path = device_sync_settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Portable versioned sync envelope written into `<sync_folder>/<file>.sync.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncEnvelope {
    pub schema_version: u32,
    pub file_name: String,
    pub device_id: String,
    pub device_name: String,
    pub updated_at_utc: String,
    pub sha256_hex: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub pushed: Vec<String>,
    pub pulled: Vec<String>,
    pub unchanged: Vec<String>,
    pub conflicts_archived: Vec<String>,
    pub completed_at_utc: String,
}

impl SyncReport {
    pub fn summary(&self) -> String {
        format!(
            "Sync complete: {} pushed, {} pulled, {} unchanged{}",
            self.pushed.len(),
            self.pulled.len(),
            self.unchanged.len(),
            if self.conflicts_archived.is_empty() {
                String::new()
            } else {
                format!(", {} conflict copy(s)", self.conflicts_archived.len())
            }
        )
    }
}

fn sha256_bytes_hex(path: &Path) -> Result<String> {
    let digest = sha256_file(path)?;
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn file_mtime_utc(path: &Path) -> DateTime<Utc> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map(DateTime::<Utc>::from)
        .unwrap_or_else(|_| Utc::now())
}

fn enabled_sync_filenames(settings: &DeviceSyncSettings) -> Vec<&'static str> {
    let mut files = Vec::new();
    if settings.sync_preferences {
        files.push("settings.json");
        files.push("custom_variables.json");
    }
    if settings.sync_templates {
        files.push("templates.json");
        files.push("export_presets.json");
    }
    if settings.sync_teams {
        files.push("teams.json");
    }
    if settings.sync_keywords {
        files.push("structured_keywords.json");
        files.push("structured_person_shown.json");
    }
    if settings.sync_shortcuts {
        files.push("shortcuts.json");
    }
    if settings.sync_ai_transcription {
        files.push("vlm_settings.json");
        files.push("transcription_settings.json");
    }
    files
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Synchronize configuration files between `local_config_dir` and `sync_dir`.
pub fn sync_directories(
    settings: &DeviceSyncSettings,
    local_config_dir: &Path,
    sync_dir: &Path,
) -> Result<SyncReport> {
    if sync_dir.as_os_str().is_empty() {
        return Err(anyhow!("Sync folder path is empty."));
    }
    std::fs::create_dir_all(local_config_dir)?;
    std::fs::create_dir_all(sync_dir)?;

    let mut report = SyncReport {
        completed_at_utc: Utc::now().to_rfc3339(),
        ..Default::default()
    };

    for fname in enabled_sync_filenames(settings) {
        let local_path = local_config_dir.join(fname);
        let remote_path = sync_dir.join(format!("{fname}.sync.json"));
        let local_exists = local_path.is_file();
        let remote_exists = remote_path.is_file();

        match (local_exists, remote_exists) {
            (false, false) => {}
            (true, false) => {
                // Push local -> remote
                let raw = std::fs::read_to_string(&local_path)
                    .with_context(|| format!("read local {fname}"))?;
                let payload: Value = serde_json::from_str(&raw)?;
                let env = SyncEnvelope {
                    schema_version: 1,
                    file_name: fname.to_string(),
                    device_id: settings.device_id.clone(),
                    device_name: settings.device_name.clone(),
                    updated_at_utc: file_mtime_utc(&local_path).to_rfc3339(),
                    sha256_hex: sha256_bytes_hex(&local_path)?,
                    payload,
                };
                write_atomic(&remote_path, serde_json::to_string_pretty(&env)?.as_bytes())?;
                report.pushed.push(fname.to_string());
            }
            (false, true) => {
                // Pull remote -> local
                let raw = std::fs::read_to_string(&remote_path)?;
                let env: SyncEnvelope = serde_json::from_str(&raw)?;
                write_atomic(&local_path, serde_json::to_string_pretty(&env.payload)?.as_bytes())?;
                report.pulled.push(fname.to_string());
            }
            (true, true) => {
                let local_sha = sha256_bytes_hex(&local_path)?;
                let remote_raw = std::fs::read_to_string(&remote_path)?;
                let remote_env: SyncEnvelope = serde_json::from_str(&remote_raw)?;
                let local_val: Value =
                    serde_json::from_str(&std::fs::read_to_string(&local_path)?)?;

                if local_sha == remote_env.sha256_hex || local_val == remote_env.payload {
                    report.unchanged.push(fname.to_string());
                    continue;
                }

                let local_dt = file_mtime_utc(&local_path);
                let remote_dt = DateTime::parse_from_rfc3339(&remote_env.updated_at_utc)
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or_else(|_| file_mtime_utc(&remote_path));

                let choose_local = match settings.conflict_policy {
                    SyncConflictPolicy::LocalWins => true,
                    SyncConflictPolicy::RemoteWins => false,
                    SyncConflictPolicy::NewestWins => local_dt >= remote_dt,
                    SyncConflictPolicy::KeepBoth => {
                        // Archive remote payload as conflict copy, then push local
                        let conflict_name = format!(
                            "{}.conflict_{}.json",
                            fname.trim_end_matches(".json"),
                            Utc::now().format("%Y%m%d_%H%M%S")
                        );
                        let conflict_path = local_config_dir.join(&conflict_name);
                        write_atomic(
                            &conflict_path,
                            serde_json::to_string_pretty(&remote_env.payload)?.as_bytes(),
                        )?;
                        report.conflicts_archived.push(conflict_name);
                        true
                    }
                };

                if choose_local {
                    let env = SyncEnvelope {
                        schema_version: 1,
                        file_name: fname.to_string(),
                        device_id: settings.device_id.clone(),
                        device_name: settings.device_name.clone(),
                        updated_at_utc: local_dt.to_rfc3339(),
                        sha256_hex: local_sha,
                        payload: local_val,
                    };
                    write_atomic(&remote_path, serde_json::to_string_pretty(&env)?.as_bytes())?;
                    report.pushed.push(fname.to_string());
                } else {
                    write_atomic(
                        &local_path,
                        serde_json::to_string_pretty(&remote_env.payload)?.as_bytes(),
                    )?;
                    report.pulled.push(fname.to_string());
                }
            }
        }
    }

    Ok(report)
}

/// Run synchronization using the active `app_config_dir()` and `settings.sync_folder`.
pub fn run_device_sync(settings: &mut DeviceSyncSettings) -> Result<SyncReport> {
    let sync_dir = PathBuf::from(settings.sync_folder.trim());
    let report = sync_directories(settings, &app_config_dir(), &sync_dir)?;
    settings.last_sync_utc = Some(report.completed_at_utc.clone());
    save_device_sync_settings(settings)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn two_devices_sync_templates_preferences_and_conflicts_cleanly() {
        let root = std::env::temp_dir().join("apa_device_sync_test");
        let _ = std::fs::remove_dir_all(&root);
        let dev_a = root.join("dev_a");
        let dev_b = root.join("dev_b");
        let shared = root.join("icloud_sync");
        std::fs::create_dir_all(&dev_a).unwrap();
        std::fs::create_dir_all(&dev_b).unwrap();

        std::fs::write(
            dev_a.join("templates.json"),
            serde_json::to_string_pretty(&json!([{"name":"Match Wire"}])).unwrap(),
        )
        .unwrap();

        let mut cfg_a = DeviceSyncSettings::default();
        cfg_a.device_id = "macbook-pro".into();
        let rep_a = sync_directories(&cfg_a, &dev_a, &shared).unwrap();
        assert_eq!(rep_a.pushed, vec!["templates.json"]);

        // Device B pulls templates.json from shared folder
        let mut cfg_b = DeviceSyncSettings::default();
        cfg_b.device_id = "mac-studio".into();
        let rep_b = sync_directories(&cfg_b, &dev_b, &shared).unwrap();
        assert_eq!(rep_b.pulled, vec!["templates.json"]);
        assert!(
            std::fs::read_to_string(dev_b.join("templates.json"))
                .unwrap()
                .contains("Match Wire")
        );

        // Repeat sync is a clean no-op
        let rep_b2 = sync_directories(&cfg_b, &dev_b, &shared).unwrap();
        assert_eq!(rep_b2.unchanged, vec!["templates.json"]);

        // Divergent edit on Device B with KeepBoth archives conflict copy
        std::fs::write(
            dev_b.join("templates.json"),
            serde_json::to_string_pretty(&json!([{"name":"Studio Wire"}])).unwrap(),
        )
        .unwrap();
        cfg_b.conflict_policy = SyncConflictPolicy::KeepBoth;
        let rep_conflict = sync_directories(&cfg_b, &dev_b, &shared).unwrap();
        assert_eq!(rep_conflict.conflicts_archived.len(), 1);
        assert_eq!(rep_conflict.pushed, vec!["templates.json"]);

        let _ = std::fs::remove_dir_all(&root);
    }
}
