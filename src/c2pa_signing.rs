//! Cryptographic C2PA signing on export (`C2PASigningService`), PKCS#12 `.p12`/`.pfx`
//! credential import, and X.509 certificate chain / trust-list validation.
//!
//! Backed by `c2patool` and `openssl` CLIs with auto-discovery and Settings configuration
//! so builds remain lightweight, cross-platform, and zero-OpenSSL-sys-compilation.

use crate::metadata::PhotoMetadata;
use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum C2paSigningAlg {
    #[default]
    Ps256,
    Es256,
    Ed25519,
}

impl C2paSigningAlg {
    pub const ALL: [Self; 3] = [Self::Ps256, Self::Es256, Self::Ed25519];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ps256 => "ps256",
            Self::Es256 => "es256",
            Self::Ed25519 => "ed25519",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ps256 => "PS256 (RSA-PSS)",
            Self::Es256 => "ES256 (ECDSA P-256)",
            Self::Ed25519 => "Ed25519",
        }
    }
}

/// Persisted C2PA signing & trust-list settings (`c2pa_signing.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct C2paSigningSettings {
    pub sign_on_export: bool,
    pub c2patool_path: String,
    pub openssl_path: String,
    pub cert_pem_path: String,
    pub private_key_pem_path: String,
    pub ca_chain_pem_path: String,
    pub trust_anchors_pem_path: String,
    pub tsa_url: String,
    pub claim_generator: String,
    pub author_name: String,
    pub alg: C2paSigningAlg,
    pub imported_subject: String,
    pub imported_issuer: String,
    pub imported_not_after: String,
}

impl Default for C2paSigningSettings {
    fn default() -> Self {
        Self {
            sign_on_export: false,
            c2patool_path: detect_cli_binary("c2patool"),
            openssl_path: detect_cli_binary("openssl"),
            cert_pem_path: String::new(),
            private_key_pem_path: String::new(),
            ca_chain_pem_path: String::new(),
            trust_anchors_pem_path: String::new(),
            tsa_url: "http://timestamp.digicert.com".to_string(),
            claim_generator: format!("Aagedal Photo Agent/{}", env!("CARGO_PKG_VERSION")),
            author_name: String::new(),
            alg: C2paSigningAlg::Ps256,
            imported_subject: String::new(),
            imported_issuer: String::new(),
            imported_not_after: String::new(),
        }
    }
}

pub fn detect_cli_binary(name: &str) -> String {
    let candidates = [
        format!("/opt/homebrew/bin/{name}"),
        format!("/usr/local/bin/{name}"),
        format!("/usr/bin/{name}"),
    ];
    for c in &candidates {
        if Path::new(c).is_file() {
            return c.clone();
        }
    }
    name.to_string()
}

pub fn c2pa_settings_path() -> PathBuf {
    app_config_dir().join("c2pa_signing.json")
}

pub fn c2pa_credentials_dir() -> PathBuf {
    app_config_dir().join("c2pa_credentials")
}

/// Loads `c2pa_signing.json`, filling unset credentials from Photo Agent (SwiftUI) (D14).
pub fn load_c2pa_settings() -> C2paSigningSettings {
    let mut settings: C2paSigningSettings = std::fs::read_to_string(c2pa_settings_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    crate::swift_c2pa::fill_from_swift(&mut settings);
    settings
}

pub fn save_c2pa_settings(settings: &C2paSigningSettings) -> Result<()> {
    crate::swift_c2pa::write_author(&settings.author_name);
    let path = c2pa_settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct C2paToolchainProbe {
    pub c2patool_found: bool,
    pub c2patool_version: Option<String>,
    pub openssl_found: bool,
    pub cert_present: bool,
    pub key_present: bool,
    pub ready_to_sign: bool,
}

pub fn probe_c2pa_toolchain(settings: &C2paSigningSettings) -> C2paToolchainProbe {
    let c2pa_bin = if settings.c2patool_path.trim().is_empty() {
        "c2patool"
    } else {
        settings.c2patool_path.trim()
    };
    let ssl_bin = if settings.openssl_path.trim().is_empty() {
        "openssl"
    } else {
        settings.openssl_path.trim()
    };
    let mut probe = C2paToolchainProbe {
        cert_present: Path::new(settings.cert_pem_path.trim()).is_file(),
        key_present: Path::new(settings.private_key_pem_path.trim()).is_file()
            || (settings.private_key_pem_path.trim().is_empty()
                && crate::swift_c2pa::swift_private_key_available()),
        ..Default::default()
    };
    if let Ok(out) = Command::new(c2pa_bin).arg("--version").output()
        && out.status.success()
    {
        probe.c2patool_found = true;
        probe.c2patool_version = Some(String::from_utf8_lossy(&out.stdout).trim().to_string());
    }
    if let Ok(out) = Command::new(ssl_bin).arg("version").output()
        && out.status.success()
    {
        probe.openssl_found = true;
    }
    probe.ready_to_sign = probe.c2patool_found && probe.cert_present && probe.key_present;
    probe
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPkcs12Info {
    pub cert_pem_path: PathBuf,
    pub key_pem_path: PathBuf,
    pub ca_chain_pem_path: Option<PathBuf>,
    pub subject: String,
    pub issuer: String,
    pub not_after: String,
}

fn run_openssl_with_pass(openssl_bin: &str, args: &[&str], passphrase: &str) -> Result<Vec<u8>> {
    if passphrase.contains(['\r', '\n', '\0']) {
        return Err(anyhow!(crate::tr!("PKCS#12 passphrase cannot contain newline or NUL characters")));
    }
    let mut child = Command::new(openssl_bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("launch openssl ('{openssl_bin}')"))?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{passphrase}")
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::BrokenPipe {
                    Ok(())
                } else {
                    Err(e)
                }
            })
            .context("write passphrase to openssl stdin")?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "openssl failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

/// Import a PKCS#12 (`.p12` / `.pfx`) signing identity using `openssl pkcs12`, writing PEM
/// certificate, CA chain, and `0600`-protected private key into `dest_dir`.
pub fn import_pkcs12_credential(
    openssl_bin: &str,
    p12_path: &Path,
    passphrase: &str,
    dest_dir: &Path,
) -> Result<ImportedPkcs12Info> {
    if !p12_path.is_file() {
        return Err(anyhow!(crate::tr!("PKCS#12 file not found: %@", p12_path.display())));
    }
    std::fs::create_dir_all(dest_dir)?;
    let p12_s = p12_path.to_string_lossy();

    let cert_bytes = run_openssl_with_pass(
        openssl_bin,
        &["pkcs12", "-in", &p12_s, "-passin", "stdin", "-clcerts", "-nokeys"],
        passphrase,
    )
    .context("extract client certificate from PKCS#12")?;

    let key_bytes = run_openssl_with_pass(
        openssl_bin,
        &["pkcs12", "-in", &p12_s, "-passin", "stdin", "-nocerts", "-nodes"],
        passphrase,
    )
    .context("extract private key from PKCS#12")?;

    let chain_bytes = run_openssl_with_pass(
        openssl_bin,
        &["pkcs12", "-in", &p12_s, "-passin", "stdin", "-cacerts", "-nokeys"],
        passphrase,
    )
    .unwrap_or_default();

    let cert_path = dest_dir.join("signing_cert.pem");
    let key_path = dest_dir.join("signing_key.pem");
    let chain_path = dest_dir.join("signing_ca_chain.pem");

    if cert_bytes.is_empty() {
        return Err(anyhow!(crate::tr!("PKCS#12 archive contained no client certificate")));
    }
    if key_bytes.is_empty() {
        return Err(anyhow!(crate::tr!("PKCS#12 archive contained no private key")));
    }

    // Combine leaf + CA chain into signing_cert.pem (c2patool expects full chain in cert PEM)
    let mut full_cert = cert_bytes.clone();
    if !chain_bytes.is_empty() {
        full_cert.push(b'\n');
        full_cert.extend_from_slice(&chain_bytes);
        std::fs::write(&chain_path, &chain_bytes)?;
    } else if chain_path.exists() {
        // Remove any stale CA chain from a prior credential import
        let _ = std::fs::remove_file(&chain_path);
    }
    std::fs::write(&cert_path, &full_cert)?;

    // Write unencrypted private key atomically with 0600 mode from creation (no world-readable window)
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key_tmp = dest_dir.join(format!("signing_key.pem.tmp.{}.{nanos}", std::process::id()));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&key_tmp)?;
        f.write_all(&key_bytes)?;
    }
    if let Err(err) = std::fs::rename(&key_tmp, &key_path) {
        let _ = std::fs::remove_file(&key_tmp);
        return Err(err.into());
    }

    let info_out = Command::new(openssl_bin)
        .args([
            "x509",
            "-in",
            &cert_path.to_string_lossy(),
            "-noout",
            "-subject",
            "-issuer",
            "-enddate",
        ])
        .output()
        .context("inspect extracted X.509 certificate")?;
    if !info_out.status.success() {
        return Err(anyhow!(
            "Failed to inspect extracted X.509 certificate: {}",
            String::from_utf8_lossy(&info_out.stderr).trim()
        ));
    }
    let info_txt = String::from_utf8_lossy(&info_out.stdout);
    let mut subject = String::new();
    let mut issuer = String::new();
    let mut not_after = String::new();
    for line in info_txt.lines() {
        if let Some(rest) = line.strip_prefix("subject=") {
            subject = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("issuer=") {
            issuer = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("notAfter=") {
            not_after = rest.trim().to_string();
        }
    }

    Ok(ImportedPkcs12Info {
        cert_pem_path: cert_path,
        key_pem_path: key_path,
        ca_chain_pem_path: (!chain_bytes.is_empty()).then_some(chain_path),
        subject,
        issuer,
        not_after,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertChainValidation {
    pub valid: bool,
    pub subject: String,
    pub issuer: String,
    pub not_after: String,
    pub detail: String,
}

/// Validate a signing certificate PEM against an optional CA chain & trust-anchor bundle using `openssl verify`.
pub fn validate_certificate_chain(
    openssl_bin: &str,
    cert_pem: &Path,
    chain_pem: Option<&Path>,
    trust_anchors_pem: Option<&Path>,
) -> Result<CertChainValidation> {
    if !cert_pem.is_file() {
        return Err(anyhow!(crate::tr!("Certificate PEM not found: %@", cert_pem.display())));
    }
    let meta_out = Command::new(openssl_bin)
        .args([
            "x509",
            "-in",
            &cert_pem.to_string_lossy(),
            "-noout",
            "-subject",
            "-issuer",
            "-enddate",
        ])
        .output()?;
    let meta_txt = String::from_utf8_lossy(&meta_out.stdout);
    let mut subject = String::new();
    let mut issuer = String::new();
    let mut not_after = String::new();
    for line in meta_txt.lines() {
        if let Some(rest) = line.strip_prefix("subject=") {
            subject = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("issuer=") {
            issuer = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("notAfter=") {
            not_after = rest.trim().to_string();
        }
    }

    let mut verify_cmd = Command::new(openssl_bin);
    verify_cmd.arg("verify");
    if let Some(ta) = trust_anchors_pem
        && ta.is_file()
    {
        verify_cmd.arg("-CAfile").arg(ta);
    }
    if let Some(ch) = chain_pem
        && ch.is_file()
    {
        verify_cmd.arg("-untrusted").arg(ch);
    }
    verify_cmd.arg(cert_pem);
    let v_out = verify_cmd.output()?;
    let combined = format!(
        "{} {}",
        String::from_utf8_lossy(&v_out.stdout).trim(),
        String::from_utf8_lossy(&v_out.stderr).trim()
    )
    .trim()
    .to_string();

    Ok(CertChainValidation {
        valid: v_out.status.success(),
        subject,
        issuer,
        not_after,
        detail: if combined.is_empty() {
            if v_out.status.success() {
                crate::tr!("Certificate chain verified").to_string()
            } else {
                crate::tr!("Certificate verification failed").to_string()
            }
        } else {
            combined
        },
    })
}

/// Build a C2PA v2 manifest definition JSON for `c2patool -m <manifest.json>`.
pub fn build_c2pa_manifest_json(
    settings: &C2paSigningSettings,
    meta: &PhotoMetadata,
    was_cropped: bool,
    had_color_edits: bool,
) -> Value {
    let author = if !settings.author_name.trim().is_empty() {
        settings.author_name.trim().to_string()
    } else if !meta.creators.is_empty() {
        meta.creators.join(", ")
    } else {
        "Photographer".to_string()
    };
    let mut actions = vec![json!({
        "action": "c2pa.edited",
        "softwareAgent": settings.claim_generator
    })];
    if had_color_edits {
        actions.push(json!({
            "action": "c2pa.color_adjustments",
            "softwareAgent": settings.claim_generator
        }));
    }
    if was_cropped {
        actions.push(json!({
            "action": "c2pa.cropped",
            "softwareAgent": settings.claim_generator
        }));
    }
    let mut manifest = json!({
        "alg": settings.alg.as_str(),
        "private_key": settings.private_key_pem_path,
        "sign_cert": settings.cert_pem_path,
        "claim_generator": settings.claim_generator,
        "assertions": [
            {
                "label": "stds.schema-org.CreativeWork",
                "data": {
                    "@context": "https://schema.org",
                    "@type": "CreativeWork",
                    "author": [{ "@type": "Person", "name": author }]
                }
            },
            {
                "label": "c2pa.actions",
                "data": { "actions": actions }
            }
        ]
    });
    if !settings.tsa_url.trim().is_empty() {
        manifest["ta_url"] = json!(settings.tsa_url.trim());
    }
    manifest
}

/// Cryptographically sign an exported image in-place using `c2patool`.
pub fn sign_exported_file_in_place(
    settings: &C2paSigningSettings,
    target_path: &Path,
    meta: &PhotoMetadata,
    was_cropped: bool,
    had_color_edits: bool,
) -> Result<()> {
    let probe = probe_c2pa_toolchain(settings);
    if !probe.c2patool_found {
        return Err(anyhow!(crate::tr!(
            "c2patool not found at '%@'. Install c2patool or set its path in Settings → Transcription & AI.",
            settings.c2patool_path
        )));
    }
    if !probe.cert_present || !probe.key_present {
        return Err(anyhow!(crate::tr!(
            "C2PA signing certificate or private key missing. Import a .p12/.pfx credential in Settings."
        )));
    }

    // SwiftUI's key lives in the keychain: materialize it only for this signing run.
    let swift_key = if settings.private_key_pem_path.trim().is_empty() {
        Some(crate::swift_c2pa::TempPrivateKey::from_keychain()?)
    } else {
        None
    };
    let effective;
    let settings = match &swift_key {
        Some(key) => {
            effective = C2paSigningSettings {
                private_key_pem_path: key.path().to_string_lossy().into_owned(),
                ..settings.clone()
            };
            &effective
        }
        None => settings,
    };
    let manifest = build_c2pa_manifest_json(settings, meta, was_cropped, had_color_edits);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let manifest_path = std::env::temp_dir().join(format!("apa_c2pa_manifest_{pid}_{nanos}.json"));
    let ext = target_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("jpg");
    let signed_tmp = target_path.with_extension(format!("c2pa_signed_{pid}_{nanos}.{ext}"));

    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&manifest_path)?;
        f.write_all(serde_json::to_string_pretty(&manifest)?.as_bytes())?;
    }

    let c2pa_bin = if settings.c2patool_path.trim().is_empty() {
        "c2patool"
    } else {
        settings.c2patool_path.trim()
    };
    let out = Command::new(c2pa_bin)
        .arg(target_path)
        .arg("-m")
        .arg(&manifest_path)
        .arg("-o")
        .arg(&signed_tmp)
        .arg("-f")
        .output()
        .with_context(|| format!("invoke c2patool ('{c2pa_bin}')"))?;
    let _ = std::fs::remove_file(&manifest_path);

    if !out.status.success() {
        let _ = std::fs::remove_file(&signed_tmp);
        return Err(anyhow!(
            "c2patool signing failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    if let Err(err) = std::fs::rename(&signed_tmp, target_path) {
        let _ = std::fs::remove_file(&signed_tmp);
        return Err(err.into());
    }
    Ok(())
}

/// Cryptographically inspect & validate an image's embedded C2PA manifest using `c2patool`.
#[allow(dead_code)]
pub fn verify_c2pa_file_with_c2patool(
    settings: &C2paSigningSettings,
    file_path: &Path,
) -> Result<Value> {
    let c2pa_bin = if settings.c2patool_path.trim().is_empty() {
        "c2patool"
    } else {
        settings.c2patool_path.trim()
    };
    let mut cmd = Command::new(c2pa_bin);
    cmd.arg(file_path);
    if !settings.trust_anchors_pem_path.trim().is_empty()
        && Path::new(settings.trust_anchors_pem_path.trim()).is_file()
    {
        cmd.arg("--trust").arg(settings.trust_anchors_pem_path.trim());
    }
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "c2patool verify failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let json: Value = serde_json::from_slice(&out.stdout)
        .context("parse JSON output from c2patool verification")?;
    Ok(json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c2pa_manifest_builder_includes_actions_author_and_tsa() {
        let mut settings = C2paSigningSettings::default();
        settings.cert_pem_path = "/keys/cert.pem".into();
        settings.private_key_pem_path = "/keys/key.pem".into();
        settings.author_name = "Truls Aagedal".into();
        settings.alg = C2paSigningAlg::Es256;

        let meta = PhotoMetadata::default();
        let manifest = build_c2pa_manifest_json(&settings, &meta, true, true);
        assert_eq!(manifest["alg"], "es256");
        assert_eq!(manifest["ta_url"], "http://timestamp.digicert.com");
        assert_eq!(
            manifest["assertions"][0]["data"]["author"][0]["name"],
            "Truls Aagedal"
        );
        let actions = manifest["assertions"][1]["data"]["actions"]
            .as_array()
            .unwrap();
        assert_eq!(actions.len(), 3);
        assert_eq!(actions[1]["action"], "c2pa.color_adjustments");
        assert_eq!(actions[2]["action"], "c2pa.cropped");
    }
}
