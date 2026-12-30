//! C2PA signing credentials shared with SwiftUI (docs/parity/gap-data-compat.md §2.4 U10,
//! K1, D14).
//!
//! SwiftUI keeps the signing certificate chain in `Certificates/signing_cert.pem` (path also in
//! `c2paCertificatePath`), the private key PEM in the keychain (`c2pa_private_key`), the author
//! in `c2paDefaultAuthor` and the C2PA trust lists in `C2PATrust/`. When Rust's own settings
//! leave a credential unset, it uses SwiftUI's. The key is never stored by Rust: it is written
//! to a private temporary file for the duration of one `c2patool` run.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};

use crate::c2pa_signing::C2paSigningSettings;
use crate::keychain::{C2PA_PRIVATE_KEY_ACCOUNT, Keychain};
use crate::swift_settings::keys;

fn existing(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}

/// SwiftUI's signing certificate chain, if imported.
pub fn swift_certificate_path() -> Option<PathBuf> {
    let defaults = crate::swift_defaults::shared();
    defaults
        .string(keys::C2PA_CERTIFICATE_PATH)
        .filter(|p| !p.trim().is_empty())
        .and_then(|p| existing(PathBuf::from(p)))
        .or_else(|| {
            existing(
                crate::app_paths::swift_app_support_dir().join("Certificates/signing_cert.pem"),
            )
        })
}

/// The official C2PA trust anchors SwiftUI downloaded.
pub fn swift_trust_anchors_path() -> Option<PathBuf> {
    existing(
        crate::app_paths::swift_app_support_dir().join("C2PATrust/official-c2pa-trust-anchors.pem"),
    )
}

/// The author as last read from SwiftUI, to tell a Rust edit from an unchanged value.
static LAST_AUTHOR: Mutex<Option<String>> = Mutex::new(None);

/// Fills credentials Rust's settings leave empty from SwiftUI's.
pub fn fill_from_swift(settings: &mut C2paSigningSettings) {
    if settings.cert_pem_path.trim().is_empty()
        && let Some(cert) = swift_certificate_path()
    {
        settings.cert_pem_path = cert.to_string_lossy().into_owned();
    }
    if settings.trust_anchors_pem_path.trim().is_empty()
        && let Some(trust) = swift_trust_anchors_path()
    {
        settings.trust_anchors_pem_path = trust.to_string_lossy().into_owned();
    }
    if settings.author_name.trim().is_empty()
        && let Some(author) = crate::swift_settings::bridge().c2pa_default_author()
    {
        settings.author_name = author;
    }
    *LAST_AUTHOR.lock().unwrap_or_else(|e| e.into_inner()) = Some(settings.author_name.clone());
}

/// Writes the author to `c2paDefaultAuthor` when the user changed it in Rust.
pub fn write_author(author: &str) {
    let mut last = LAST_AUTHOR.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_deref() == Some(author) {
        return;
    }
    let defaults = crate::swift_defaults::shared();
    let result = if author.trim().is_empty() {
        defaults.remove(keys::C2PA_DEFAULT_AUTHOR)
    } else {
        defaults.set_string(keys::C2PA_DEFAULT_AUTHOR, author.trim())
    };
    if let Err(err) = result {
        eprintln!("Could not share the C2PA author with Photo Agent (SwiftUI): {err:#}");
    }
    *last = Some(author.to_string());
}

/// True when SwiftUI's signing key is in the keychain (cached briefly: Settings probes often).
pub fn swift_private_key_available() -> bool {
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, value)) = *cache
        && at.elapsed() < Duration::from_secs(10)
    {
        return value;
    }
    let value = Keychain::shared().contains(C2PA_PRIVATE_KEY_ACCOUNT);
    *cache = Some((Instant::now(), value));
    value
}

/// SwiftUI's private key in a 0600 file inside a fresh 0700 directory, removed on drop.
pub struct TempPrivateKey {
    dir: PathBuf,
    path: PathBuf,
}

impl TempPrivateKey {
    pub fn from_keychain() -> Result<Self> {
        let pem = Keychain::shared()
            .load(C2PA_PRIVATE_KEY_ACCOUNT)
            .filter(|k| k.contains("PRIVATE KEY"))
            .ok_or_else(|| {
                anyhow!("C2PA private key missing. Import a .p12/.pfx credential in Settings.")
            })?;
        Self::write(&pem)
    }

    fn write(pem: &str) -> Result<Self> {
        use std::io::Write;
        let dir =
            std::env::temp_dir().join(format!("apa-c2pa-{}", crate::swift_codable::new_uuid()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir)?;
        let path = dir.join("signing_key.pem");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let guard = Self { dir, path };
        options.open(&guard.path)?.write_all(pem.as_bytes())?;
        Ok(guard)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempPrivateKey {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_key_is_private_and_removed() {
        let key =
            TempPrivateKey::write("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n")
                .unwrap();
        let path = key.path().to_path_buf();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let dir_mode = std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(dir_mode & 0o777, 0o700);
        }
        drop(key);
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }
}
