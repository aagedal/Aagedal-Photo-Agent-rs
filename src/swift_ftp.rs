//! FTP / FTPS / SFTP destinations shared with SwiftUI (docs/parity/gap-data-compat.md §2.4 U9,
//! K1, D14).
//!
//! SwiftUI keeps connections in the `ftpConnections` defaults key (JSON `Data`, an array of
//! `FTPConnection`) and each password in the keychain as `ftpConnection-<UUID>`. Rust's remote
//! upload destinations are now those connections:
//! - host, port, username, remote path and protocol map to `UploadDestination.target` /
//!   `protocol`; the password comes from the keychain;
//! - Rust-only fields (render mode, export before upload, a `$ENV` password reference) live in
//!   `upload_destination_extras.json` in Rust's state dir, keyed by connection id;
//! - SwiftUI-only fields (`allowInsecureHostVerification`, learned server quirks, the
//!   acknowledged security) are preserved on write;
//! - local-folder destinations stay in `upload_destinations.json`, without passwords.
//!
//! On first run, remote destinations from `upload_destinations.json` are added to
//! `ftpConnections` and their plaintext passwords moved to the keychain (placeholder
//! `*.example` servers are skipped); the old file is kept as a `.pre-swift-compat` backup.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::keychain::{Keychain, ftp_account};
use crate::swift_codable::{SwiftJsonFormat, normalize_uuid, to_swift_json};
use crate::swift_defaults::{DefaultsValue, SwiftDefaults};
use crate::upload::{UploadDestination, UploadProtocol, UploadRenderMode};

pub const FTP_CONNECTIONS_KEY: &str = "ftpConnections";
const MIGRATION_ID: &str = "upload-destinations-v1";

/// Rust-only fields of a remote destination.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Extras {
    render_mode: UploadRenderMode,
    export_before_upload: bool,
    /// A `$ENV_VAR` password reference (never a secret).
    password_env: Option<String>,
}

pub struct FtpStore<'a> {
    pub defaults: &'a SwiftDefaults,
    pub keychain: &'a Keychain,
    pub extras_path: PathBuf,
    pub state_dir: PathBuf,
    /// Connection id → (JSON as last read, destination as handed to the app).
    baseline: Mutex<HashMap<String, (Value, UploadDestination)>>,
}

fn default_port(protocol: UploadProtocol) -> i64 {
    if protocol == UploadProtocol::Sftp {
        22
    } else {
        21
    }
}

/// Splits a Rust target (`[scheme://]host[:port][/path]`) into host, port and remote path.
fn parse_target(target: &str, protocol: UploadProtocol) -> (String, i64, String) {
    let t = target.trim();
    let t = ["ftps://", "sftp://", "ftp://"]
        .iter()
        .find_map(|p| {
            t.get(..p.len())
                .filter(|s| s.eq_ignore_ascii_case(p))
                .map(|_| &t[p.len()..])
        })
        .unwrap_or(t);
    let (host_port, path) = match t.find('/') {
        Some(i) => (&t[..i], t[i..].trim_end_matches('/').to_string()),
        None => (t, String::new()),
    };
    let path = if path.is_empty() {
        "/".to_string()
    } else {
        path
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => {
            (h.to_string(), p.parse().unwrap_or(default_port(protocol)))
        }
        _ => (host_port.to_string(), default_port(protocol)),
    };
    (host, port, path)
}

fn target_for(host: &str, port: i64, path: &str, protocol: UploadProtocol) -> String {
    let mut target = host.to_string();
    if port != default_port(protocol) {
        target.push_str(&format!(":{port}"));
    }
    let path = path.trim();
    if !path.is_empty() && path != "/" {
        if !path.starts_with('/') {
            target.push('/');
        }
        target.push_str(path.trim_end_matches('/'));
    }
    target
}

fn protocol_of(raw: &Map<String, Value>) -> UploadProtocol {
    let flag = |k: &str| raw.get(k).and_then(Value::as_bool).unwrap_or(false);
    if flag("useSFTP") {
        UploadProtocol::Sftp
    } else if flag("useTLS") {
        UploadProtocol::Ftps
    } else {
        UploadProtocol::Ftp
    }
}

fn comparable(d: &UploadDestination) -> Value {
    serde_json::to_value(d).unwrap_or(Value::Null)
}

impl<'a> FtpStore<'a> {
    pub fn new(defaults: &'a SwiftDefaults, keychain: &'a Keychain, state_dir: PathBuf) -> Self {
        Self {
            defaults,
            keychain,
            extras_path: state_dir.join("upload_destination_extras.json"),
            state_dir,
            baseline: Mutex::new(HashMap::new()),
        }
    }

    fn connections(&self) -> Vec<Value> {
        self.defaults
            .json::<Value>(FTP_CONNECTIONS_KEY)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
    }

    fn write_connections(&self, list: &[Value]) -> anyhow::Result<()> {
        let text = to_swift_json(
            &Value::Array(list.to_vec()),
            SwiftJsonFormat::COMPACT_SORTED,
        );
        self.defaults.set(
            FTP_CONNECTIONS_KEY,
            Some(DefaultsValue::data(text.into_bytes())),
        )
    }

    fn extras(&self) -> BTreeMap<String, Extras> {
        std::fs::read(&self.extras_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save_extras(&self, extras: &BTreeMap<String, Extras>) {
        if let Ok(bytes) = serde_json::to_vec_pretty(extras) {
            let _ = crate::swift_codable::write_atomic(&self.extras_path, &bytes);
        }
    }

    fn destination_from(
        &self,
        raw: &Map<String, Value>,
        extras: Option<&Extras>,
    ) -> Option<UploadDestination> {
        let id = raw
            .get("id")
            .and_then(Value::as_str)
            .and_then(normalize_uuid)?;
        let protocol = protocol_of(raw);
        let text = |k: &str| raw.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let port = raw
            .get("port")
            .and_then(Value::as_i64)
            .unwrap_or(default_port(protocol));
        let path = raw.get("remotePath").and_then(Value::as_str).unwrap_or("/");
        let extras = extras.cloned().unwrap_or(Extras {
            render_mode: UploadRenderMode::default(),
            export_before_upload: true,
            password_env: None,
        });
        let password = match &extras.password_env {
            Some(env) => env.clone(),
            None => self.keychain.load(&ftp_account(&id)).unwrap_or_default(),
        };
        Some(UploadDestination {
            id,
            name: text("name"),
            protocol,
            target: target_for(&text("host"), port, path, protocol),
            username: text("username"),
            password,
            export_before_upload: extras.export_before_upload,
            render_mode: extras.render_mode,
        })
    }

    /// The SwiftUI keys a Rust destination sets.
    fn known_keys(d: &UploadDestination) -> Map<String, Value> {
        let (host, port, path) = parse_target(&d.target, d.protocol);
        let mut map = Map::new();
        map.insert("id".into(), json!(d.id));
        map.insert("name".into(), json!(d.name));
        map.insert("host".into(), json!(host));
        map.insert("port".into(), json!(port));
        map.insert("username".into(), json!(d.username));
        map.insert("remotePath".into(), json!(path));
        map.insert("useSFTP".into(), json!(d.protocol == UploadProtocol::Sftp));
        map.insert("useTLS".into(), json!(d.protocol == UploadProtocol::Ftps));
        map
    }

    /// Stores a password change: `$ENV` references in the extras, secrets in the keychain.
    fn store_password(&self, id: &str, password: &str, extras: &mut Extras) {
        if password.starts_with('$') {
            extras.password_env = Some(password.to_string());
            return;
        }
        extras.password_env = None;
        let account = ftp_account(id);
        let result = if password.is_empty() {
            self.keychain.delete(&account)
        } else {
            self.keychain.save(&account, password)
        };
        if let Err(err) = result {
            eprintln!("Could not store the FTP password in the keychain: {err:#}");
        }
    }

    /// One-time import of Rust's remote destinations. Returns true when any were moved.
    fn migrate_once(&self, legacy: &[UploadDestination]) -> bool {
        let mut moved = 0;
        let ran = crate::compat_migrations::run_once_in(&self.state_dir, MIGRATION_ID, || {
            let mut connections = self.connections();
            let mut extras = self.extras();
            for d in legacy
                .iter()
                .filter(|d| d.protocol != UploadProtocol::LocalFolder)
            {
                let (host, port, path) = parse_target(&d.target, d.protocol);
                if host.is_empty() || host.to_ascii_lowercase().ends_with(".example") {
                    continue;
                }
                let duplicate = connections.iter().any(|c| {
                    c.get("host").and_then(Value::as_str) == Some(host.as_str())
                        && c.get("username").and_then(Value::as_str) == Some(d.username.as_str())
                        && c.get("port")
                            .and_then(Value::as_i64)
                            .unwrap_or(default_port(d.protocol))
                            == port
                        && c.get("remotePath").and_then(Value::as_str).unwrap_or("/") == path
                });
                if duplicate {
                    continue;
                }
                let id = normalize_uuid(&d.id).unwrap_or_else(crate::swift_codable::new_uuid);
                let dest = UploadDestination {
                    id: id.clone(),
                    ..d.clone()
                };
                connections.push(Value::Object(Self::known_keys(&dest)));
                let mut extra = Extras {
                    render_mode: d.render_mode,
                    export_before_upload: d.export_before_upload,
                    password_env: None,
                };
                self.store_password(&id, &d.password, &mut extra);
                extras.insert(id, extra);
                moved += 1;
            }
            if moved > 0 {
                self.write_connections(&connections)?;
                self.save_extras(&extras);
            }
            Ok(moved)
        });
        ran.is_some() && moved > 0
    }

    /// The raw `FTPConnection` JSON for `id` (case-insensitive UUID); no secrets.
    #[allow(dead_code)] // Used by the Deliver pane.
    pub fn connection_json(&self, id: &str) -> Option<Value> {
        let wanted = normalize_uuid(id)?;
        self.connections().into_iter().find(|raw| {
            raw.get("id")
                .and_then(Value::as_str)
                .and_then(normalize_uuid)
                .is_some_and(|found| found == wanted)
        })
    }

    /// Records `firstUploadAcknowledgedSecurity` on connection `id`, as SwiftUI does after the
    /// user acknowledges an insecure first delivery. Other connection keys are kept.
    #[allow(dead_code)] // Used by the Deliver pane.
    pub fn acknowledge_first_upload(&self, id: &str, security: &Value) -> anyhow::Result<()> {
        let wanted = normalize_uuid(id).ok_or_else(|| anyhow::anyhow!("Invalid connection id."))?;
        let mut list = self.connections();
        let entry = list
            .iter_mut()
            .find(|raw| {
                raw.get("id")
                    .and_then(Value::as_str)
                    .and_then(normalize_uuid)
                    .is_some_and(|found| found == wanted)
            })
            .ok_or_else(|| anyhow::anyhow!("The delivery connection is not configured."))?;
        if let Some(map) = entry.as_object_mut() {
            map.insert("firstUploadAcknowledgedSecurity".into(), security.clone());
        }
        self.write_connections(&list)
    }

    /// Remote destinations from SwiftUI, then Rust's local folders. `legacy` is the content of
    /// `upload_destinations.json` (empty when it doesn't exist). The flag is true when the
    /// one-time migration moved remote destinations out of that file.
    pub fn load(&self, legacy: &[UploadDestination]) -> (Vec<UploadDestination>, bool) {
        let migrated = self.migrate_once(legacy);
        let extras = self.extras();
        let mut baseline = self.baseline.lock().unwrap_or_else(|e| e.into_inner());
        baseline.clear();
        let mut out = Vec::new();
        for raw in self.connections() {
            let Some(map) = raw.as_object() else { continue };
            let id = map
                .get("id")
                .and_then(Value::as_str)
                .and_then(normalize_uuid);
            let Some(dest) = self.destination_from(map, id.as_ref().and_then(|id| extras.get(id)))
            else {
                continue;
            };
            baseline.insert(dest.id.clone(), (raw.clone(), dest.clone()));
            out.push(dest);
        }
        out.extend(
            legacy
                .iter()
                .filter(|d| d.protocol == UploadProtocol::LocalFolder)
                .cloned(),
        );
        (out, migrated)
    }

    /// Writes remote destinations to SwiftUI and returns what stays in
    /// `upload_destinations.json` (local folders).
    pub fn save(&self, dests: &[UploadDestination]) -> Vec<UploadDestination> {
        let mut baseline = self.baseline.lock().unwrap_or_else(|e| e.into_inner());
        let disk = self.connections();
        let mut extras = self.extras();
        let disk_by_id: HashMap<String, Value> = disk
            .iter()
            .filter_map(|v| Some((v.get("id")?.as_str().and_then(normalize_uuid)?, v.clone())))
            .collect();
        let mut out: Vec<Value> = Vec::new();
        let mut written: HashSet<String> = HashSet::new();
        for d in dests
            .iter()
            .filter(|d| d.protocol != UploadProtocol::LocalFolder)
        {
            let id = normalize_uuid(&d.id)
                .unwrap_or_else(|| crate::swift_codable::uuid_from_seed(&d.id));
            if !written.insert(id.clone()) {
                continue;
            }
            let d = UploadDestination {
                id: id.clone(),
                ..d.clone()
            };
            let previous = baseline.get(&id).map(|(_, p)| p.clone());
            if previous
                .as_ref()
                .is_some_and(|p| comparable(p) == comparable(&d))
            {
                // Untouched in Rust: keep SwiftUI's version, or honour its deletion.
                if let Some(raw) = disk_by_id.get(&id) {
                    out.push(raw.clone());
                }
                continue;
            }
            let mut base = disk_by_id
                .get(&id)
                .or_else(|| baseline.get(&id).map(|(raw, _)| raw))
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            crate::swift_codable::merge_known_keys(&mut base, Self::known_keys(&d));
            let extra = extras.entry(id.clone()).or_insert_with(|| Extras {
                export_before_upload: true,
                ..Extras::default()
            });
            extra.render_mode = d.render_mode;
            extra.export_before_upload = d.export_before_upload;
            if previous.as_ref().map(|p| p.password.as_str()) != Some(d.password.as_str()) {
                self.store_password(&id, &d.password, extra);
            }
            let raw = Value::Object(base);
            baseline.insert(id, (raw.clone(), d));
            out.push(raw);
        }
        // Connections Rust never saw were added in SwiftUI meanwhile: keep them. Ones it saw
        // but no longer has were deleted here.
        for raw in &disk {
            let Some(id) = raw
                .get("id")
                .and_then(Value::as_str)
                .and_then(normalize_uuid)
            else {
                out.push(raw.clone());
                continue;
            };
            if written.contains(&id) {
                continue;
            }
            if baseline.contains_key(&id) {
                let _ = self.keychain.delete(&ftp_account(&id));
                extras.remove(&id);
                baseline.remove(&id);
            } else {
                out.push(raw.clone());
            }
        }
        if out != disk
            && let Err(err) = self.write_connections(&out)
        {
            eprintln!("Could not save FTP connections for Photo Agent (SwiftUI): {err:#}");
        }
        self.save_extras(&extras);
        dests
            .iter()
            .filter(|d| d.protocol == UploadProtocol::LocalFolder)
            .map(|d| UploadDestination {
                password: String::new(),
                ..d.clone()
            })
            .collect()
    }
}

/// The store over SwiftUI's real preferences and keychain; `None` where there is no shared
/// keychain (off macOS), so callers keep their previous storage.
pub fn shared() -> Option<&'static FtpStore<'static>> {
    static KEYCHAIN: OnceLock<Keychain> = OnceLock::new();
    static STORE: OnceLock<Option<FtpStore<'static>>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            let keychain = KEYCHAIN.get_or_init(Keychain::shared);
            keychain.is_available().then(|| {
                FtpStore::new(
                    crate::swift_defaults::shared(),
                    keychain,
                    crate::app_paths::rust_state_dir(),
                )
            })
        })
        .as_ref()
}

/// Keeps `path` as a `.pre-swift-compat` copy before it is rewritten without remote
/// destinations.
pub fn backup_legacy_file(path: &Path) {
    let mut backup = path.as_os_str().to_owned();
    backup.push(crate::compat_migrations::BACKUP_SUFFIX);
    let backup = PathBuf::from(backup);
    if !backup.exists() {
        let _ = std::fs::copy(path, &backup);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (PathBuf, SwiftDefaults, Keychain) {
        let dir = std::env::temp_dir().join(format!(
            "apa-swift-ftp-{}",
            crate::swift_codable::new_uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        let keychain = Keychain::file(dir.join("keychain.json"));
        (dir, defaults, keychain)
    }

    const SWIFT_ID: &str = "6F9A2C1E-1111-4222-8333-444455556666";

    fn swift_connections(defaults: &SwiftDefaults) {
        let list = json!([{
            "id": SWIFT_ID, "name": "NTB", "host": "ftp.ntb.example.no", "port": 2121,
            "username": "photo", "remotePath": "/incoming/", "useSFTP": false, "useTLS": true,
            "allowInsecureHostVerification": false, "serverRefusesRename": true,
            "renameRefusalCount": 2, "serverRefusesTemporaryName": false
        }]);
        let text = to_swift_json(&list, SwiftJsonFormat::COMPACT_SORTED);
        defaults
            .set(
                FTP_CONNECTIONS_KEY,
                Some(DefaultsValue::data(text.into_bytes())),
            )
            .unwrap();
    }

    #[test]
    fn swift_connections_load_with_keychain_passwords_and_round_trip() {
        let (dir, defaults, keychain) = setup();
        swift_connections(&defaults);
        keychain.save(&ftp_account(SWIFT_ID), "s3cret").unwrap();
        let store = FtpStore::new(&defaults, &keychain, dir.clone());
        let local = UploadDestination::default();
        let (dests, migrated) = store.load(std::slice::from_ref(&local));
        assert!(!migrated);
        assert_eq!(dests.len(), 2);
        let ntb = &dests[0];
        assert_eq!(ntb.id, SWIFT_ID);
        assert_eq!(ntb.protocol, UploadProtocol::Ftps);
        assert_eq!(ntb.target, "ftp.ntb.example.no:2121/incoming");
        assert_eq!(ntb.password, "s3cret");

        // Saving unchanged keeps SwiftUI's bytes; the local folder stays local without a password.
        let before = defaults.data(FTP_CONNECTIONS_KEY).unwrap();
        let kept = store.save(&dests);
        assert_eq!(defaults.data(FTP_CONNECTIONS_KEY).unwrap(), before);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].protocol, UploadProtocol::LocalFolder);

        // Editing keeps SwiftUI-only fields; a new password goes to the keychain only.
        let mut edited = dests.clone();
        edited[0].username = "desk".into();
        edited[0].password = "n3w".into();
        edited[0].render_mode = UploadRenderMode::SkipEdited;
        store.save(&edited);
        let list: Value = defaults.json(FTP_CONNECTIONS_KEY).unwrap();
        assert_eq!(list[0]["username"], "desk");
        assert_eq!(list[0]["serverRefusesRename"], true);
        assert_eq!(list[0]["port"], 2121);
        assert!(
            !String::from_utf8(defaults.data(FTP_CONNECTIONS_KEY).unwrap())
                .unwrap()
                .contains("n3w")
        );
        assert_eq!(
            keychain.load(&ftp_account(SWIFT_ID)).as_deref(),
            Some("n3w")
        );
        let (reloaded, _) = store.load(&[]);
        assert_eq!(reloaded[0].render_mode, UploadRenderMode::SkipEdited);

        // Deleting in Rust removes the connection and its keychain item.
        store.save(&[]);
        assert_eq!(
            defaults.json::<Value>(FTP_CONNECTIONS_KEY).unwrap(),
            json!([])
        );
        assert_eq!(keychain.load(&ftp_account(SWIFT_ID)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plaintext_passwords_migrate_once_and_placeholders_are_skipped() {
        let (dir, defaults, keychain) = setup();
        let store = FtpStore::new(&defaults, &keychain, dir.clone());
        let legacy = vec![
            UploadDestination {
                name: "Agency".into(),
                protocol: UploadProtocol::Sftp,
                target: "sftp://upload.agency.no:2222/photos/".into(),
                username: "me".into(),
                password: "plain".into(),
                ..UploadDestination::default()
            },
            UploadDestination {
                name: "Env".into(),
                protocol: UploadProtocol::Ftp,
                target: "ftp.env.no".into(),
                username: "u".into(),
                password: "$FTP_PASSWORD".into(),
                ..UploadDestination::default()
            },
            crate::upload::default_upload_destinations()[1].clone(), // ftp.agency.example
        ];
        let (dests, migrated) = store.load(&legacy);
        assert!(migrated);
        let remote: Vec<_> = dests
            .iter()
            .filter(|d| d.protocol != UploadProtocol::LocalFolder)
            .collect();
        assert_eq!(remote.len(), 2);
        assert_eq!(remote[0].target, "upload.agency.no:2222/photos");
        assert_eq!(remote[0].password, "plain");
        assert_eq!(remote[1].password, "$FTP_PASSWORD");
        let stored = String::from_utf8(defaults.data(FTP_CONNECTIONS_KEY).unwrap()).unwrap();
        assert!(!stored.contains("plain"), "no password in ftpConnections");
        assert_eq!(
            keychain.load(&ftp_account(&remote[0].id)).as_deref(),
            Some("plain")
        );
        assert_eq!(keychain.load(&ftp_account(&remote[1].id)), None);

        // Second launch: no second import.
        let store = FtpStore::new(&defaults, &keychain, dir.clone());
        let (again, migrated) = store.load(&legacy);
        assert!(!migrated);
        assert_eq!(
            again
                .iter()
                .filter(|d| d.protocol != UploadProtocol::LocalFolder)
                .count(),
            2
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Read-only check of this machine's real `ftpConnections` (no keychain access):
    /// `APA_REAL_DEFAULTS=1 cargo test --bin aagedal-photo-agent -- --ignored real_ftp`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn real_ftp_connections_map_losslessly() {
        if std::env::var_os("APA_REAL_DEFAULTS").is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("apa-real-ftp-{}", crate::swift_codable::new_uuid()));
        let defaults = SwiftDefaults::cf_domain(crate::app_paths::BUNDLE_ID);
        let keychain = Keychain::file(dir.join("keychain.json"));
        let store = FtpStore::new(&defaults, &keychain, dir.clone());
        let raw = store.connections();
        let mut lossless = 0;
        for value in &raw {
            let map = value.as_object().unwrap();
            let dest = store.destination_from(map, None).unwrap();
            let mut merged = map.clone();
            crate::swift_codable::merge_known_keys(&mut merged, FtpStore::known_keys(&dest));
            if &merged == map {
                lossless += 1;
            } else {
                let changed: Vec<_> = merged.iter().filter(|(k, v)| map.get(*k) != Some(*v)).map(|(k, _)| k.clone()).collect();
                println!("{:?} changes {changed:?}", dest.protocol);
            }
        }
        println!("connections={} lossless={lossless}", raw.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn targets_parse_like_the_uploader() {
        assert_eq!(
            parse_target("host.no", UploadProtocol::Ftp),
            ("host.no".into(), 21, "/".into())
        );
        assert_eq!(
            parse_target("SFTP://h:2200/a/b/", UploadProtocol::Sftp),
            ("h".into(), 2200, "/a/b".into())
        );
        assert_eq!(target_for("h", 22, "/", UploadProtocol::Sftp), "h");
        assert_eq!(target_for("h", 990, "in", UploadProtocol::Ftps), "h:990/in");
    }
}
