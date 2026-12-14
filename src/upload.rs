use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UploadProtocol {
    #[default]
    LocalFolder,
    Ftp,
    Ftps,
    Sftp,
}

impl UploadProtocol {
    pub const ALL: [UploadProtocol; 4] = [
        Self::LocalFolder,
        Self::Ftp,
        Self::Ftps,
        Self::Sftp,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LocalFolder => "Local / NAS Folder",
            Self::Ftp => "FTP",
            Self::Ftps => "FTPS (TLS)",
            Self::Sftp => "SFTP (SSH)",
        }
    }

    pub fn scheme(self) -> &'static str {
        match self {
            Self::LocalFolder => "file",
            Self::Ftp => "ftp",
            Self::Ftps => "ftps",
            Self::Sftp => "sftp",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadDestination {
    pub name: String,
    pub protocol: UploadProtocol,
    /// Local directory path (for `LocalFolder`) or `host[:port]/remote/dir` (for FTP/FTPS/SFTP).
    pub target: String,
    pub username: String,
    /// Optional password or `$ENV_VAR` reference for FTP/FTPS/SFTP (ignored for LocalFolder).
    pub password: String,
    /// If true, render through the active Export Preset before uploading; otherwise upload original file.
    pub export_before_upload: bool,
}

impl Default for UploadDestination {
    fn default() -> Self {
        let default_dir = dirs::picture_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Uploaded");
        Self {
            name: "Local Agency Hotfolder".to_string(),
            protocol: UploadProtocol::LocalFolder,
            target: default_dir.to_string_lossy().to_string(),
            username: String::new(),
            password: String::new(),
            export_before_upload: true,
        }
    }
}

pub fn default_upload_destinations() -> Vec<UploadDestination> {
    let uploaded_dir = dirs::picture_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Uploaded");
    vec![
        UploadDestination {
            name: "Local Agency Hotfolder".to_string(),
            protocol: UploadProtocol::LocalFolder,
            target: uploaded_dir.to_string_lossy().to_string(),
            username: String::new(),
            password: String::new(),
            export_before_upload: true,
        },
        UploadDestination {
            name: "Wire Desk FTPS".to_string(),
            protocol: UploadProtocol::Ftps,
            target: "ftp.agency.example/incoming".to_string(),
            username: "photographer".to_string(),
            password: String::new(),
            export_before_upload: true,
        },
        UploadDestination {
            name: "Newsroom SFTP".to_string(),
            protocol: UploadProtocol::Sftp,
            target: "sftp.newsroom.example/uploads".to_string(),
            username: "desk".to_string(),
            password: String::new(),
            export_before_upload: true,
        },
    ]
}

pub fn load_upload_destinations() -> Vec<UploadDestination> {
    let path = app_config_dir().join("upload_destinations.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<UploadDestination>>(&text)
        && !list.is_empty()
    {
        return list;
    }
    default_upload_destinations()
}

pub fn save_upload_destinations(dests: &[UploadDestination]) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(dests) {
        let _ = std::fs::write(dir.join("upload_destinations.json"), json);
    }
}

/// Per-folder record of uploaded photos (persisted in `<folder>/.apa_uploaded.json`),
/// driving the blue checkmark badge on thumbnails in the Browser grid.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadRecord {
    pub destination: String,
    pub uploaded_at: String,
    pub uploaded_filename: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UploadedTracker {
    /// Keyed by source photo file name (e.g. `"TRA03167_edit.jpg"`).
    pub records: BTreeMap<String, Vec<UploadRecord>>,
}

impl UploadedTracker {
    pub fn load(folder: &Path) -> Self {
        let path = folder.join(".apa_uploaded.json");
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(tracker) = serde_json::from_str::<Self>(&text)
        {
            return tracker;
        }
        Self::default()
    }

    pub fn save(&self, folder: &Path) -> Result<()> {
        let path = folder.join(".apa_uploaded.json");
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, json).with_context(|| format!("write {}", path.display()))?;
        Ok(())
    }

    pub fn mark_uploaded(
        &mut self,
        source_file_name: &str,
        destination_name: &str,
        uploaded_filename: &str,
    ) {
        let entry = self
            .records
            .entry(source_file_name.to_string())
            .or_default();
        entry.push(UploadRecord {
            destination: destination_name.to_string(),
            uploaded_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            uploaded_filename: uploaded_filename.to_string(),
        });
    }

    pub fn is_uploaded(&self, source_file_name: &str) -> bool {
        self.records
            .get(source_file_name)
            .map(|v| !v.is_empty())
            .unwrap_or(false)
    }

    pub fn last_destination(&self, source_file_name: &str) -> Option<&str> {
        self.records
            .get(source_file_name)
            .and_then(|v| v.last())
            .map(|r| r.destination.as_str())
    }

    pub fn rename_photo_references(&mut self, old_name: &str, new_name: &str) -> bool {
        if let Some(recs) = self.records.remove(old_name) {
            self.records.insert(new_name.to_string(), recs);
            true
        } else {
            false
        }
    }

    pub fn recent_records(&self, limit: usize) -> Vec<(String, UploadRecord)> {
        let mut flat: Vec<(String, UploadRecord)> = self
            .records
            .iter()
            .flat_map(|(photo, recs)| recs.iter().map(move |r| (photo.clone(), r.clone())))
            .collect();
        flat.sort_by(|a, b| {
            b.1.uploaded_at
                .cmp(&a.1.uploaded_at)
                .then_with(|| a.0.cmp(&b.0))
        });
        flat.truncate(limit);
        flat
    }

    pub fn total_delivered_photos(&self) -> usize {
        self.records.values().filter(|v| !v.is_empty()).count()
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }
}

fn build_curl_auth_config(dest: &UploadDestination) -> Option<String> {
    if dest.username.trim().is_empty() {
        return None;
    }
    let resolved_pw = if let Some(env_name) = dest.password.strip_prefix('$') {
        std::env::var(env_name).unwrap_or_default()
    } else {
        dest.password.clone()
    };
    let user_val = if resolved_pw.is_empty() {
        dest.username.trim().to_string()
    } else {
        format!("{}:{}", dest.username.trim(), resolved_pw)
    };
    let escaped = user_val.replace('\\', "\\\\").replace('"', "\\\"");
    Some(format!("user = \"{escaped}\"\n"))
}

fn run_curl_command(mut cmd: Command, stdin_config: Option<String>) -> Result<std::process::Output> {
    if let Some(cfg) = stdin_config {
        use std::io::Write;
        use std::process::Stdio;
        cmd.arg("--config").arg("-");
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| "failed to invoke `curl`")?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(cfg.as_bytes());
        }
        child.wait_with_output().with_context(|| "wait for `curl`")
    } else {
        cmd.output().with_context(|| "failed to invoke `curl`")
    }
}

/// Verify that an upload destination is reachable and writable without transferring a real photo.
pub fn test_upload_destination(dest: &UploadDestination) -> Result<String> {
    let target = dest.target.trim();
    if target.is_empty() {
        return Err(anyhow!("Upload destination target is empty"));
    }

    match dest.protocol {
        UploadProtocol::LocalFolder => {
            let dest_dir = expand_tilde(target);
            std::fs::create_dir_all(&dest_dir)
                .with_context(|| format!("create upload folder {}", dest_dir.display()))?;
            let probe = dest_dir.join(format!(".apa_write_probe_{}", std::process::id()));
            std::fs::write(&probe, b"ok")
                .with_context(|| format!("folder is not writable: {}", dest_dir.display()))?;
            let _ = std::fs::remove_file(&probe);
            Ok(format!("Folder writable: {}", dest_dir.display()))
        }
        UploadProtocol::Ftp | UploadProtocol::Ftps | UploadProtocol::Sftp => {
            let explicit_ftps = dest.protocol == UploadProtocol::Ftps
                && !target.to_ascii_lowercase().starts_with("ftps://");
            let clean_target = target
                .trim_start_matches("ftp://")
                .trim_start_matches("ftps://")
                .trim_start_matches("sftp://")
                .trim_end_matches('/');
            let scheme = if explicit_ftps {
                "ftp"
            } else {
                dest.protocol.scheme()
            };
            let url = format!("{scheme}://{clean_target}/");

            let mut cmd = Command::new("curl");
            cmd.arg("--silent")
                .arg("--show-error")
                .arg("--fail")
                .arg("--connect-timeout")
                .arg("12")
                .arg("--max-time")
                .arg("20")
                .arg("--list-only");
            if dest.protocol == UploadProtocol::Ftps {
                cmd.arg("--ssl-reqd");
            }
            let stdin_config = build_curl_auth_config(dest);
            cmd.arg(&url);

            let output = run_curl_command(cmd, stdin_config)?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(anyhow!(
                    "Connection test failed ({}): {}",
                    dest.protocol.label(),
                    if stderr.is_empty() {
                        format!("exit {}", output.status)
                    } else {
                        stderr
                    }
                ));
            }
            Ok(format!("Connected ({}) to {url}", dest.protocol.label()))
        }
    }
}

/// Upload a prepared local file to the configured destination.
pub fn upload_file_to_destination(file_path: &Path, dest: &UploadDestination) -> Result<String> {
    if !file_path.is_file() {
        return Err(anyhow!("Source file does not exist: {}", file_path.display()));
    }
    let file_name = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow!("Invalid file name for {}", file_path.display()))?;

    let target = dest.target.trim();
    if target.is_empty() {
        return Err(anyhow!("Upload destination target is empty"));
    }

    match dest.protocol {
        UploadProtocol::LocalFolder => {
            let dest_dir = expand_tilde(target);
            std::fs::create_dir_all(&dest_dir)
                .with_context(|| format!("create upload folder {}", dest_dir.display()))?;
            let out_path = dest_dir.join(file_name);
            // Atomic temp+rename so hotfolder watchers never ingest partial files
            let tmp_path = dest_dir.join(format!(
                ".{file_name}.apa_upload_{}",
                std::process::id()
            ));
            std::fs::copy(file_path, &tmp_path).with_context(|| {
                format!("copy {} -> {}", file_path.display(), tmp_path.display())
            })?;
            std::fs::rename(&tmp_path, &out_path).with_context(|| {
                format!("finalize {} -> {}", tmp_path.display(), out_path.display())
            })?;
            Ok(out_path.display().to_string())
        }
        UploadProtocol::Ftp | UploadProtocol::Ftps | UploadProtocol::Sftp => {
            let explicit_ftps = dest.protocol == UploadProtocol::Ftps
                && !target.to_ascii_lowercase().starts_with("ftps://");
            let clean_target = target
                .trim_start_matches("ftp://")
                .trim_start_matches("ftps://")
                .trim_start_matches("sftp://")
                .trim_end_matches('/');
            // Standard wire-agency FTPS uses explicit TLS (`ftp://` + `--ssl-reqd` on port 21),
            // while `ftps://` prefix forces implicit TLS (port 990).
            let scheme = if explicit_ftps {
                "ftp"
            } else {
                dest.protocol.scheme()
            };
            let encoded_name = percent_encode_path_segment(file_name);
            let url = format!("{scheme}://{clean_target}/{encoded_name}");

            let mut cmd = Command::new("curl");
            cmd.arg("--silent")
                .arg("--show-error")
                .arg("--fail")
                .arg("--connect-timeout")
                .arg("20")
                .arg("--ftp-create-dirs")
                .arg("-T")
                .arg(file_path);

            if dest.protocol == UploadProtocol::Ftps {
                cmd.arg("--ssl-reqd");
            }

            // Pass credentials via stdin `--config -` instead of `-u user:pass` argv so passwords never leak in `ps`
            let stdin_config = build_curl_auth_config(dest);
            cmd.arg(&url);

            let output = run_curl_command(cmd, stdin_config)?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(anyhow!(
                    "Remote upload failed ({}): {}",
                    dest.protocol.label(),
                    if stderr.is_empty() {
                        format!("exit {}", output.status)
                    } else {
                        stderr
                    }
                ));
            }
            Ok(url)
        }
    }
}

fn percent_encode_path_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_folder_upload_and_tracker_roundtrip() {
        let base = std::env::temp_dir().join(format!(
            "apa_upload_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let src_dir = base.join("src");
        let dst_dir = base.join("hotfolder");
        std::fs::create_dir_all(&src_dir).unwrap();

        let src_file = src_dir.join("TRA03167_edit.jpg");
        std::fs::write(&src_file, b"fake-jpeg-bytes").unwrap();

        let dest = UploadDestination {
            name: "Agency Hotfolder".to_string(),
            protocol: UploadProtocol::LocalFolder,
            target: dst_dir.to_string_lossy().to_string(),
            username: String::new(),
            password: String::new(),
            export_before_upload: false,
        };

        let delivered = upload_file_to_destination(&src_file, &dest).unwrap();
        assert!(PathBuf::from(delivered).is_file());
        assert_eq!(
            std::fs::read(dst_dir.join("TRA03167_edit.jpg")).unwrap(),
            b"fake-jpeg-bytes"
        );
        let probe_msg = test_upload_destination(&dest).unwrap();
        assert!(probe_msg.contains("Folder writable"));

        let mut tracker = UploadedTracker::default();
        assert!(!tracker.is_uploaded("TRA03167_edit.jpg"));
        tracker.mark_uploaded("TRA03167_edit.jpg", &dest.name, "TRA03167_edit.jpg");
        tracker.save(&src_dir).unwrap();

        let reloaded = UploadedTracker::load(&src_dir);
        assert!(reloaded.is_uploaded("TRA03167_edit.jpg"));
        assert_eq!(reloaded.total_delivered_photos(), 1);
        assert_eq!(reloaded.recent_records(10).len(), 1);
        assert_eq!(
            reloaded.last_destination("TRA03167_edit.jpg"),
            Some("Agency Hotfolder")
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
