use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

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
            Self::LocalFolder => tr!("Local / NAS Folder"),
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

/// Per-destination upload render mode matching SwiftUI PR #150 (`FTPUploadRenderMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UploadRenderMode {
    /// Render RAW files and photos with edits, crops, rotations, or Anonymizer redactions.
    #[default]
    RawAndEdited,
    /// Render every queued photo to JPEG before upload.
    All,
    /// Upload non-RAW originals without baking edits (still renders RAW and redacted photos).
    SkipEdited,
}

impl UploadRenderMode {
    pub const ALL: [Self; 3] = [Self::RawAndEdited, Self::All, Self::SkipEdited];

    pub fn label(self) -> &'static str {
        match self {
            Self::RawAndEdited => tr!("RAW & Edited"),
            Self::All => tr!("All"),
            Self::SkipEdited => tr!("Skip Edited"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::RawAndEdited => {
                tr!("Renders RAW, edited, cropped, rotated, or redacted photos to JPEG; sends untouched JPEGs as original.")
            }
            Self::All => tr!("Renders every queued photo through the active Export Preset before upload."),
            Self::SkipEdited => {
                tr!("Uploads original non-RAW files without Develop edits; RAW & Anonymizer-redacted photos always render.")
            }
        }
    }
}

/// Resolved per-file render decision for the Upload queue UI & executor (PR #150).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadFileDecision {
    pub should_render: bool,
    pub is_raw: bool,
    pub is_edited: bool,
    pub is_cropped: bool,
    pub is_rotated: bool,
    pub is_redacted: bool,
    pub skipped_edits: bool,
    pub reasons: Vec<&'static str>,
}

impl UploadFileDecision {
    pub fn badge_label(&self) -> &'static str {
        if self.should_render {
            tr!("Render JPEG")
        } else {
            tr!("Original")
        }
    }

    pub fn tooltip(&self) -> String {
        if self.should_render {
            if self.reasons.is_empty() {
                tr!("Will render to JPEG before upload").to_string()
            } else {
                tr!("Will render to JPEG: %@", self.reasons.join(", "))
            }
        } else if self.skipped_edits {
            tr!("Uploading original file (Develop edits skipped by Skip Edited mode)").to_string()
        } else {
            tr!("Uploading original file unchanged").to_string()
        }
    }
}

/// Evaluate whether a queued upload photo should render to JPEG (fail-closed on active redactions).
pub fn evaluate_upload_render_decision(
    is_raw: bool,
    edits: &crate::edits::EditSettings,
    mode: UploadRenderMode,
) -> UploadFileDecision {
    let is_redacted = edits.has_active_redactions();
    let is_cropped = !edits.crop.is_full() || edits.straighten_degrees.abs() >= 0.01;
    let is_rotated = edits.rotation_quarter_turns != 0 || edits.flip_horizontal || edits.flip_vertical;
    let is_edited = !edits.is_identity();

    let mut reasons = Vec::new();
    if is_raw {
        reasons.push(tr!("RAW"));
    }
    if is_redacted {
        reasons.push(tr!("Anonymizer active"));
    }
    if is_cropped {
        reasons.push(tr!("crop"));
    }
    if is_rotated {
        reasons.push(tr!("rotation"));
    }
    if is_edited && !is_redacted {
        reasons.push(tr!("develop edits"));
    }

    let (should_render, skipped_edits) = match mode {
        UploadRenderMode::All => {
            if reasons.is_empty() {
                reasons.push(tr!("Render All selected"));
            }
            (true, false)
        }
        UploadRenderMode::RawAndEdited => {
            (is_raw || is_redacted || is_edited, false)
        }
        UploadRenderMode::SkipEdited => {
            if is_raw || is_redacted {
                (true, false)
            } else {
                (false, is_edited)
            }
        }
    };

    UploadFileDecision {
        should_render,
        is_raw,
        is_edited,
        is_cropped,
        is_rotated,
        is_redacted,
        skipped_edits,
        reasons,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UploadDestination {
    /// Stable id; for FTP/FTPS/SFTP it is the SwiftUI `FTPConnection.id` (see
    /// [`crate::swift_ftp`]).
    #[serde(default = "crate::swift_codable::new_uuid")]
    pub id: String,
    pub name: String,
    pub protocol: UploadProtocol,
    /// Local directory path (for `LocalFolder`) or `host[:port]/remote/dir` (for FTP/FTPS/SFTP).
    pub target: String,
    pub username: String,
    /// Optional password or `$ENV_VAR` reference for FTP/FTPS/SFTP (ignored for LocalFolder).
    pub password: String,
    /// Legacy boolean kept for backwards compatibility with older configs.
    pub export_before_upload: bool,
    /// Per-destination render strategy (`RAW & Edited`, `All`, `Skip Edited`, PR #150).
    pub render_mode: UploadRenderMode,
}

impl Default for UploadDestination {
    fn default() -> Self {
        let default_dir = dirs::picture_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Uploaded");
        Self {
            id: crate::swift_codable::new_uuid(),
            name: "Local Agency Hotfolder".to_string(),
            protocol: UploadProtocol::LocalFolder,
            target: default_dir.to_string_lossy().to_string(),
            username: String::new(),
            password: String::new(),
            export_before_upload: true,
            render_mode: UploadRenderMode::RawAndEdited,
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
            id: crate::swift_codable::new_uuid(),
            name: "Local Agency Hotfolder".to_string(),
            protocol: UploadProtocol::LocalFolder,
            target: uploaded_dir.to_string_lossy().to_string(),
            username: String::new(),
            password: String::new(),
            export_before_upload: true,
            render_mode: UploadRenderMode::RawAndEdited,
        },
        UploadDestination {
            id: crate::swift_codable::new_uuid(),
            name: "Wire Desk FTPS".to_string(),
            protocol: UploadProtocol::Ftps,
            target: "ftp.agency.example/incoming".to_string(),
            username: "photographer".to_string(),
            password: String::new(),
            export_before_upload: true,
            render_mode: UploadRenderMode::RawAndEdited,
        },
        UploadDestination {
            id: crate::swift_codable::new_uuid(),
            name: "Newsroom SFTP".to_string(),
            protocol: UploadProtocol::Sftp,
            target: "sftp.newsroom.example/uploads".to_string(),
            username: "desk".to_string(),
            password: String::new(),
            export_before_upload: true,
            render_mode: UploadRenderMode::RawAndEdited,
        },
    ]
}

/// Upload destinations. On macOS, FTP/FTPS/SFTP destinations are SwiftUI's `ftpConnections`
/// with keychain passwords, and `upload_destinations.json` keeps local folders (see
/// [`crate::swift_ftp`]).
pub fn load_upload_destinations() -> Vec<UploadDestination> {
    let path = app_config_dir().join("upload_destinations.json");
    let stored = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<UploadDestination>>(&text).ok());
    if let Some(store) = crate::swift_ftp::shared() {
        let (list, migrated) = store.load(stored.as_deref().unwrap_or_default());
        // Passwords now live in the keychain: rewrite the file without remote destinations.
        // (Never under the data-dir override, which this config path doesn't follow.)
        if migrated && crate::app_paths::data_dir_override().is_none() {
            crate::swift_ftp::backup_legacy_file(&path);
            write_upload_destinations_file(&store.save(&list));
        }
        if !list.is_empty() {
            return list;
        }
        // Not the placeholder FTP servers: they would be written to SwiftUI's list.
        return vec![UploadDestination::default()];
    }
    stored
        .filter(|list| !list.is_empty())
        .unwrap_or_else(default_upload_destinations)
}

pub fn save_upload_destinations(dests: &[UploadDestination]) {
    match crate::swift_ftp::shared() {
        Some(store) => write_upload_destinations_file(&store.save(dests)),
        None => write_upload_destinations_file(dests),
    }
}

fn write_upload_destinations_file(dests: &[UploadDestination]) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(dests) {
        let path = dir.join("upload_destinations.json");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = path.with_extension(format!("json.tmp.{}.{nanos}", std::process::id()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        if let Ok(mut f) = opts.open(&tmp) {
            use std::io::Write;
            if f.write_all(json.as_bytes()).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            } else {
                let _ = std::fs::remove_file(&tmp);
            }
        }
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
    let user_clean = dest.username.trim().replace(['\r', '\n', '\0'], "");
    if user_clean.is_empty() {
        return None;
    }
    let resolved_pw = if let Some(env_name) = dest.password.strip_prefix('$') {
        std::env::var(env_name).unwrap_or_default()
    } else {
        dest.password.clone()
    }
    .replace(['\r', '\n', '\0'], "");
    let user_val = if resolved_pw.is_empty() {
        user_clean
    } else {
        format!("{user_clean}:{resolved_pw}")
    };
    let escaped = user_val.replace('\\', "\\\\").replace('"', "\\\"");
    Some(format!("user = \"{escaped}\"\n"))
}

fn run_curl_command_cancellable(
    mut cmd: Command,
    stdin_config: Option<String>,
    cancel: &AtomicBool,
) -> Result<std::process::Output> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("Upload cancelled"));
    }
    if stdin_config.is_some() {
        cmd.arg("--config").arg("-");
    }
    let mut child = cmd
        .stdin(if stdin_config.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| "failed to invoke `curl`")?;
    if let Some(cfg) = stdin_config
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(cfg.as_bytes());
    }
    // Drain stdout/stderr concurrently on helper threads so large remote directory listings
    // (`--list-only`) never deadlock the child on a full OS pipe buffer.
    const MAX_CAPTURE_BYTES: u64 = 4 * 1024 * 1024;
    let stdout_handle = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.take(MAX_CAPTURE_BYTES).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.take(MAX_CAPTURE_BYTES).read_to_end(&mut buf);
            buf
        })
    });
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(anyhow!("Upload cancelled"));
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(err) => return Err(err).with_context(|| "poll `curl`"),
        }
    };
    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

fn run_curl_command(cmd: Command, stdin_config: Option<String>) -> Result<std::process::Output> {
    let never = AtomicBool::new(false);
    run_curl_command_cancellable(cmd, stdin_config, &never)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteUploadPlan {
    pub upload_url: String,
    pub final_url: String,
    pub post_quotes: Vec<String>,
}

/// Build an atomic remote upload plan: uploads to a hidden `.apa_tmp_*` filename first and then
/// issues a post-transfer atomic rename (`RNFR`/`RNTO` on FTP/FTPS, `rename` on SFTP) so wire
/// agency hotfolders never ingest half-uploaded files.
pub fn build_remote_upload_plan(
    file_name: &str,
    dest: &UploadDestination,
    tmp_token: u32,
) -> Result<RemoteUploadPlan> {
    let target = dest.target.trim();
    if target.is_empty() {
        return Err(anyhow!("Upload destination target is empty"));
    }
    if target.contains(['\r', '\n', '\0']) || file_name.contains(['\r', '\n', '\0']) {
        return Err(anyhow!("Upload target or filename contains illegal control characters"));
    }
    let lower_target = target.to_ascii_lowercase();
    let explicit_ftps = dest.protocol == UploadProtocol::Ftps && !lower_target.starts_with("ftps://");
    let stripped_target = if lower_target.starts_with("ftps://") {
        &target[7..]
    } else if lower_target.starts_with("sftp://") {
        &target[7..]
    } else if lower_target.starts_with("ftp://") {
        &target[6..]
    } else {
        target
    };
    let clean_target = stripped_target.trim_end_matches('/');
    let scheme = if explicit_ftps {
        "ftp"
    } else {
        dest.protocol.scheme()
    };

    let tmp_name = format!(".apa_tmp_{tmp_token}_{file_name}");
    let encoded_tmp = percent_encode_path_segment(&tmp_name);
    let encoded_final = percent_encode_path_segment(file_name);
    let upload_url = format!("{scheme}://{clean_target}/{encoded_tmp}");
    let final_url = format!("{scheme}://{clean_target}/{encoded_final}");

    // Extract remote directory path after host[:port] for SFTP `rename` commands
    let remote_dir = clean_target
        .split_once('/')
        .map(|(_, path)| format!("/{}", path.trim_matches('/')))
        .unwrap_or_default();

    let post_quotes = match dest.protocol {
        UploadProtocol::Ftp | UploadProtocol::Ftps => vec![
            format!("-RNFR {tmp_name}"),
            format!("-RNTO {file_name}"),
        ],
        UploadProtocol::Sftp => {
            let esc_sftp = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
            let src_remote = if remote_dir.is_empty() {
                tmp_name.clone()
            } else {
                format!("{remote_dir}/{tmp_name}")
            };
            let dst_remote = if remote_dir.is_empty() {
                file_name.to_string()
            } else {
                format!("{remote_dir}/{file_name}")
            };
            vec![format!(
                "-rename \"{}\" \"{}\"",
                esc_sftp(&src_remote),
                esc_sftp(&dst_remote)
            )]
        }
        UploadProtocol::LocalFolder => Vec::new(),
    };

    Ok(RemoteUploadPlan {
        upload_url,
        final_url,
        post_quotes,
    })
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
            Ok(tr!("Folder writable: %@", dest_dir.display()))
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
            Ok(tr!("Connected (%@) to %@", dest.protocol.label(), url))
        }
    }
}

/// Upload a prepared local file to the configured destination.
#[allow(dead_code)]
pub fn upload_file_to_destination(file_path: &Path, dest: &UploadDestination) -> Result<String> {
    let never = AtomicBool::new(false);
    upload_file_to_destination_cancellable(file_path, dest, &never)
}

/// Upload a prepared local file with cooperative cancellation, transfer timeout, and atomic
/// temp-name + rename delivery on both Local and FTP/FTPS/SFTP destinations.
pub fn upload_file_to_destination_cancellable(
    file_path: &Path,
    dest: &UploadDestination,
    cancel: &AtomicBool,
) -> Result<String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("Upload cancelled"));
    }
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
            if let Err(err) = std::fs::copy(file_path, &tmp_path) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err).with_context(|| {
                    format!("copy {} -> {}", file_path.display(), tmp_path.display())
                });
            }
            if cancel.load(Ordering::Relaxed) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(anyhow!("Upload cancelled"));
            }
            std::fs::rename(&tmp_path, &out_path).with_context(|| {
                format!("finalize {} -> {}", tmp_path.display(), out_path.display())
            })?;
            Ok(out_path.display().to_string())
        }
        UploadProtocol::Ftp | UploadProtocol::Ftps | UploadProtocol::Sftp => {
            let plan = build_remote_upload_plan(file_name, dest, std::process::id())?;

            let mut cmd = Command::new("curl");
            cmd.arg("--silent")
                .arg("--show-error")
                .arg("--fail")
                .arg("--connect-timeout")
                .arg("20")
                .arg("--max-time")
                .arg("300")
                .arg("--ftp-create-dirs")
                .arg("-T")
                .arg(file_path);

            if dest.protocol == UploadProtocol::Ftps {
                cmd.arg("--ssl-reqd");
            }
            for q in &plan.post_quotes {
                cmd.arg("-Q").arg(q);
            }

            // Pass credentials via stdin `--config -` instead of `-u user:pass` argv so passwords never leak in `ps`
            let stdin_config = build_curl_auth_config(dest);
            cmd.arg(&plan.upload_url);

            let output = run_curl_command_cancellable(cmd, stdin_config, cancel)?;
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
            Ok(plan.final_url)
        }
    }
}

/// Observes an uploaded file on an FTP/FTPS/SFTP destination with `curl --head`:
/// `Ok(Some(size))` when it exists (size if the server reports one), `Ok(None)` when the server
/// says it does not exist, `Err` when nothing could be observed.
pub fn remote_file_size(
    file_name: &str,
    dest: &UploadDestination,
    cancel: &AtomicBool,
) -> Result<Option<Option<i64>>> {
    if dest.protocol == UploadProtocol::LocalFolder {
        let path = expand_tilde(dest.target.trim()).join(file_name);
        return Ok(std::fs::metadata(path).ok().map(|m| Some(m.len() as i64)));
    }
    let plan = build_remote_upload_plan(file_name, dest, 0)?;
    let mut cmd = Command::new("curl");
    cmd.arg("--silent")
        .arg("--show-error")
        .arg("--connect-timeout")
        .arg("20")
        .arg("--max-time")
        .arg("60")
        .arg("--head");
    if dest.protocol == UploadProtocol::Ftps {
        cmd.arg("--ssl-reqd");
    }
    cmd.arg(&plan.final_url);
    let output = run_curl_command_cancellable(cmd, build_curl_auth_config(dest), cancel)?;
    match output.status.code() {
        Some(0) => {
            let text = String::from_utf8_lossy(&output.stdout);
            let size = text.lines().find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<i64>().ok())
                    .flatten()
            });
            Ok(Some(size))
        }
        // CURLE_REMOTE_FILE_NOT_FOUND / FTP "file not found" (RETR/SIZE 550).
        Some(78) | Some(19) => Ok(None),
        _ => Err(anyhow!("The remote file could not be observed.")),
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
            id: crate::swift_codable::new_uuid(),
            name: "Agency Hotfolder".to_string(),
            protocol: UploadProtocol::LocalFolder,
            target: dst_dir.to_string_lossy().to_string(),
            username: String::new(),
            password: String::new(),
            export_before_upload: false,
            render_mode: UploadRenderMode::SkipEdited,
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

    #[test]
    fn remote_upload_plan_uses_atomic_temp_name_and_post_rename() {
        let ftps = UploadDestination {
            id: crate::swift_codable::new_uuid(),
            name: "Wire FTPS".to_string(),
            protocol: UploadProtocol::Ftps,
            target: "ftp.agency.example/incoming/sports/".to_string(),
            username: "photog".to_string(),
            password: "secret".to_string(),
            export_before_upload: true,
            render_mode: UploadRenderMode::RawAndEdited,
        };
        let plan = build_remote_upload_plan("TRA001.jpg", &ftps, 4242).unwrap();
        assert_eq!(
            plan.upload_url,
            "ftp://ftp.agency.example/incoming/sports/.apa_tmp_4242_TRA001.jpg"
        );
        assert_eq!(
            plan.final_url,
            "ftp://ftp.agency.example/incoming/sports/TRA001.jpg"
        );
        assert_eq!(
            plan.post_quotes,
            vec![
                "-RNFR .apa_tmp_4242_TRA001.jpg".to_string(),
                "-RNTO TRA001.jpg".to_string()
            ]
        );

        let sftp = UploadDestination {
            id: crate::swift_codable::new_uuid(),
            name: "Desk SFTP".to_string(),
            protocol: UploadProtocol::Sftp,
            target: "sftp://desk.example/uploads".to_string(),
            username: "photog".to_string(),
            password: String::new(),
            export_before_upload: false,
            render_mode: UploadRenderMode::SkipEdited,
        };
        let splan = build_remote_upload_plan("TRA001.jpg", &sftp, 99).unwrap();
        assert_eq!(
            splan.upload_url,
            "sftp://desk.example/uploads/.apa_tmp_99_TRA001.jpg"
        );
        assert_eq!(
            splan.post_quotes,
            vec!["-rename \"/uploads/.apa_tmp_99_TRA001.jpg\" \"/uploads/TRA001.jpg\"".to_string()]
        );
    }

    #[test]
    fn local_upload_respects_cancellation() {
        let base = std::env::temp_dir().join(format!(
            "apa_upload_cancel_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let src = base.join("a.jpg");
        std::fs::write(&src, b"bytes").unwrap();
        let dest = UploadDestination {
            id: crate::swift_codable::new_uuid(),
            name: "Local".to_string(),
            protocol: UploadProtocol::LocalFolder,
            target: base.join("out").to_string_lossy().to_string(),
            username: String::new(),
            password: String::new(),
            export_before_upload: false,
            render_mode: UploadRenderMode::SkipEdited,
        };
        let cancel = AtomicBool::new(true);
        let res = upload_file_to_destination_cancellable(&src, &dest, &cancel);
        assert!(res.is_err());
        assert!(!base.join("out").join("a.jpg").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn upload_render_mode_decisions_respect_raw_edits_all_and_fail_closed_redactions() {
        let clean = crate::edits::EditSettings::default();
        let mut edited = crate::edits::EditSettings::default();
        edited.exposure = 0.75;
        let mut redacted = crate::edits::EditSettings::default();
        redacted.redactions.push(crate::edits::RedactRegion::default());

        // Untouched JPEG: renders only in All mode
        assert!(!evaluate_upload_render_decision(false, &clean, UploadRenderMode::RawAndEdited).should_render);
        assert!(evaluate_upload_render_decision(false, &clean, UploadRenderMode::All).should_render);
        assert!(!evaluate_upload_render_decision(false, &clean, UploadRenderMode::SkipEdited).should_render);

        // Edited JPEG: renders in RawAndEdited & All; skipped in SkipEdited
        assert!(evaluate_upload_render_decision(false, &edited, UploadRenderMode::RawAndEdited).should_render);
        let skip_dec = evaluate_upload_render_decision(false, &edited, UploadRenderMode::SkipEdited);
        assert!(!skip_dec.should_render);
        assert!(skip_dec.skipped_edits);

        // Redacted JPEG: ALWAYS renders even in SkipEdited mode (fail-closed privacy!)
        let red_dec = evaluate_upload_render_decision(false, &redacted, UploadRenderMode::SkipEdited);
        assert!(red_dec.should_render);
        assert!(red_dec.is_redacted);
        assert_eq!(red_dec.badge_label(), "Render JPEG");

        // RAW file always renders
        assert!(evaluate_upload_render_decision(true, &clean, UploadRenderMode::SkipEdited).should_render);
    }
}
