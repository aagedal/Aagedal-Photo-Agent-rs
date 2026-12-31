//! Adobe DNG Converter fallback service (matching SwiftUI `AdobeDNGConverterService`).
//!
//! When `rawler` encounters an unsupported/brand-new camera RAW format, this service
//! transparently converts the RAW file via the user's installed Adobe DNG Converter CLI
//! into a deterministic cached `.dng` inside `<config>/dng_cache/` so decoding, Develop,
//! and Export succeed seamlessly.

use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DngConverterSettings {
    pub enabled: bool,
    pub converter_path: String,
    pub cache_dir: String,
    pub compressed: bool,
    /// DNG compatibility version flag (e.g. `"15.3"` -> `-dng1.7` / `-cr15.3`).
    pub camera_raw_compat: String,
}

impl Default for DngConverterSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            converter_path: detect_adobe_dng_converter(),
            cache_dir: app_config_dir()
                .join("dng_cache")
                .to_string_lossy()
                .to_string(),
            compressed: true,
            camera_raw_compat: "15.3".to_string(),
        }
    }
}

pub fn detect_adobe_dng_converter() -> String {
    let candidates = [
        "/Applications/Adobe DNG Converter.app/Contents/MacOS/Adobe DNG Converter",
        "/usr/local/bin/dng_converter",
        "/usr/bin/adobe-dng-converter",
        "C:\\Program Files\\Adobe\\Adobe DNG Converter\\Adobe DNG Converter.exe",
    ];
    for c in candidates {
        if Path::new(c).is_file() {
            return c.to_string();
        }
    }
    "/Applications/Adobe DNG Converter.app/Contents/MacOS/Adobe DNG Converter".to_string()
}

pub fn dng_converter_settings_path() -> PathBuf {
    app_config_dir().join("dng_converter.json")
}

pub fn load_dng_converter_settings() -> DngConverterSettings {
    std::fs::read_to_string(dng_converter_settings_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_dng_converter_settings(settings: &DngConverterSettings) -> Result<()> {
    let path = dng_converter_settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn is_dng_converter_available(settings: &DngConverterSettings) -> bool {
    settings.enabled
        && !settings.converter_path.trim().is_empty()
        && Path::new(settings.converter_path.trim()).is_file()
}

/// Deterministic cached `.dng` filename keyed by canonical path + file size + mtime.
pub fn cached_dng_path_for(settings: &DngConverterSettings, raw_path: &Path) -> PathBuf {
    let mut h = DefaultHasher::new();
    raw_path.to_string_lossy().hash(&mut h);
    if let Ok(md) = std::fs::metadata(raw_path) {
        md.len().hash(&mut h);
        if let Ok(mt) = md.modified()
            && let Ok(dur) = mt.duration_since(std::time::UNIX_EPOCH)
        {
            dur.as_secs().hash(&mut h);
        }
    }
    let stem = raw_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("raw");
    let dir = if settings.cache_dir.trim().is_empty() {
        app_config_dir().join("dng_cache")
    } else {
        PathBuf::from(settings.cache_dir.trim())
    };
    dir.join(format!("{stem}_{:016x}.dng", h.finish()))
}

/// Build the Adobe DNG Converter CLI arguments for converting `raw_path` to `out_dng`.
pub fn build_dng_converter_args(
    settings: &DngConverterSettings,
    raw_path: &Path,
    out_dng: &Path,
) -> Vec<String> {
    let out_dir = out_dng
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ".".to_string());
    let out_name = out_dng
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("converted.dng")
        .to_string();
    let mut args = vec![
        if settings.compressed { "-c" } else { "-u" }.to_string(),
        "-p1".to_string(),
        "-d".to_string(),
        out_dir,
        "-o".to_string(),
        out_name,
    ];
    let compat = settings.camera_raw_compat.trim();
    if !compat.is_empty() && compat.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        args.push(format!("-cr{compat}"));
    }
    args.push(raw_path.to_string_lossy().to_string());
    args
}

/// Convert an unsupported RAW file into a cached DNG using Adobe DNG Converter, returning
/// the cached `.dng` path immediately if already converted.
pub fn convert_raw_to_cached_dng(
    settings: &DngConverterSettings,
    raw_path: &Path,
) -> Result<PathBuf> {
    if !settings.enabled {
        return Err(anyhow!(tr!("Adobe DNG Converter fallback is disabled in Settings.")));
    }
    let out_dng = cached_dng_path_for(settings, raw_path);
    if out_dng.is_file()
        && std::fs::metadata(&out_dng).is_ok_and(|m| m.len() > 1024)
    {
        return Ok(out_dng);
    }
    let bin = settings.converter_path.trim();
    if bin.is_empty() || !Path::new(bin).is_file() {
        return Err(anyhow!(tr!(
            "Adobe DNG Converter binary not found at '%@'. Install Adobe DNG Converter or configure its path in Settings.",
            bin
        )));
    }
    if let Some(parent) = out_dng.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Stage conversion into a unique sibling temp `.dng` before atomic rename so concurrent
    // callers never observe a half-written cache file and failed runs never poison the cache.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_dng = out_dng.with_extension(format!("tmp.{}.{nanos}.dng", std::process::id()));
    let args = build_dng_converter_args(settings, raw_path, &tmp_dng);
    let output = Command::new(bin)
        .args(&args)
        .output()
        .with_context(|| format!("launch Adobe DNG Converter ('{bin}')"))?;
    if !output.status.success() || !tmp_dng.is_file() {
        let _ = std::fs::remove_file(&tmp_dng);
        return Err(anyhow!(tr!(
            "Adobe DNG Converter failed (exit %@): %@",
            format!("{:?}", output.status.code()),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    if let Err(err) = std::fs::rename(&tmp_dng, &out_dng) {
        let _ = std::fs::remove_file(&tmp_dng);
        return Err(err.into());
    }
    Ok(out_dng)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dng_converter_cache_path_and_cli_args_are_deterministic() {
        let mut settings = DngConverterSettings::default();
        settings.cache_dir = "/tmp/dng_cache_test".into();
        settings.compressed = true;
        settings.camera_raw_compat = "15.3".into();

        let raw = Path::new("/shoots/NEWCAM_001.CR3");
        let cached = cached_dng_path_for(&settings, raw);
        assert!(cached.to_string_lossy().starts_with("/tmp/dng_cache_test/NEWCAM_001_"));
        assert_eq!(cached.extension().and_then(|e| e.to_str()), Some("dng"));

        let args = build_dng_converter_args(&settings, raw, &cached);
        assert!(args.contains(&"-c".to_string()));
        assert!(args.contains(&"-p1".to_string()));
        assert!(args.contains(&"-cr15.3".to_string()));
        assert_eq!(args.last().unwrap(), "/shoots/NEWCAM_001.CR3");
    }
}
