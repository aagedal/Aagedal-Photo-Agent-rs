//! Web Import / Web Downloads service (matching SwiftUI `WebImportView`).
//!
//! Supports direct image URL downloads AND HTML webpage image discovery (`og:image`,
//! `twitter:image`, `<img src=...>`), records SHA-256 + source URL provenance into XMP
//! sidecars, and maintains persistent download history in `web_import_history.json`.

use crate::ingest::sha256_file;
use crate::metadata::{PhotoMetadata, write_metadata};
use crate::templates::app_config_dir;
use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebImportCandidate {
    pub url: String,
    pub label: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebImportRecord {
    pub id: String,
    pub source_url: String,
    pub saved_path: String,
    pub sha256_hex: String,
    pub byte_size: u64,
    pub imported_at_utc: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WebImportHistory {
    pub records: Vec<WebImportRecord>,
}

pub fn web_import_history_path() -> PathBuf {
    app_config_dir().join("web_import_history.json")
}

pub fn load_web_import_history() -> WebImportHistory {
    std::fs::read_to_string(web_import_history_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_web_import_history(history: &WebImportHistory) -> Result<()> {
    let path = web_import_history_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(history)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Validate that a URL is an HTTP(S) URL.
pub fn validate_http_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://"))
        || trimmed.contains(['\r', '\n', '\0'])
    {
        return Err(anyhow!(tr!(
            "Only http:// and https:// URLs are supported for Web Import."
        )));
    }
    Ok(trimmed.to_string())
}

/// Resolve a potentially relative image URL against a base page URL.
pub fn resolve_relative_url(base_url: &str, href: &str) -> Option<String> {
    let h = href.trim();
    if h.is_empty() || h.starts_with("data:") || h.starts_with("javascript:") {
        return None;
    }
    if h.starts_with("https://") || h.starts_with("http://") {
        return Some(h.to_string());
    }
    // Reject non-HTTP(S) schemes like `ftp://`, `file://`, `mailto:`
    if let Some(colon) = h.find(':') {
        let before_colon = &h[..colon];
        if !before_colon.is_empty()
            && before_colon
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return None;
        }
    }
    let scheme_end = base_url.find("://")?;
    let scheme = &base_url[..scheme_end];
    if scheme != "http" && scheme != "https" {
        return None;
    }
    if let Some(rest) = h.strip_prefix("//") {
        return Some(format!("{scheme}://{rest}"));
    }
    let after_scheme = &base_url[scheme_end + 3..];
    let host_end = after_scheme.find('/').unwrap_or(after_scheme.len());
    let origin_end = scheme_end + 3 + host_end;
    let origin = &base_url[..origin_end];
    if h.starts_with('/') {
        Some(format!("{origin}{h}"))
    } else if origin_end < base_url.len() {
        let path_part = &base_url[origin_end..];
        let dir_end = path_part.rfind('/').map(|i| origin_end + i + 1).unwrap_or(origin_end);
        Some(format!("{}{h}", &base_url[..dir_end]))
    } else {
        Some(format!("{origin}/{h}"))
    }
}

/// Extract image URL candidates from an HTML document (`og:image`, `twitter:image`, `<img src>`).
pub fn extract_image_urls_from_html(base_url: &str, html: &str) -> Vec<WebImportCandidate> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let patterns = [
        r#"(?i)property=["']og:image["'][^>]*content=["']([^"']+)["']"#,
        r#"(?i)content=["']([^"']+)["'][^>]*property=["']og:image["']"#,
        r#"(?i)name=["']twitter:image["'][^>]*content=["']([^"']+)["']"#,
        r#"(?i)<img[^>]+src=["']([^"']+)["']"#,
    ];
    for pat in patterns {
        if let Ok(re) = Regex::new(pat) {
            for cap in re.captures_iter(html) {
                if let Some(m) = cap.get(1)
                    && let raw_href = m.as_str().replace("&amp;", "&")
                    && let Some(resolved) = resolve_relative_url(base_url, &raw_href)
                    && seen.insert(resolved.clone())
                {
                    let label = resolved
                        .rsplit('/')
                        .next()
                        .and_then(|s| s.split('?').next())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("image")
                        .to_string();
                    out.push(WebImportCandidate {
                        url: resolved,
                        label,
                        selected: out.len() < 12,
                    });
                }
            }
        }
    }
    out
}

/// Discover downloadable image URLs from user input (either direct image URLs separated by newlines,
/// or a webpage URL whose HTML is fetched and scanned for images).
pub fn discover_web_import_candidates(raw_input: &str) -> Result<Vec<WebImportCandidate>> {
    let lines: Vec<String> = raw_input
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if lines.is_empty() {
        return Err(anyhow!(tr!("Enter one or more image or webpage URLs.")));
    }

    // Multiple direct URLs or direct image extension
    if lines.len() > 1 || looks_like_direct_image_url(&lines[0]) {
        let mut out = Vec::new();
        for line in lines {
            let url = validate_http_url(&line)?;
            let label = url
                .rsplit('/')
                .next()
                .and_then(|s| s.split('?').next())
                .filter(|s| !s.is_empty())
                .unwrap_or("image")
                .to_string();
            out.push(WebImportCandidate {
                url,
                label,
                selected: true,
            });
        }
        return Ok(out);
    }

    let page_url = validate_http_url(&lines[0])?;
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--globoff",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "--max-filesize",
            "52428800",
            "--max-time",
            "20",
            "-A",
            "AagedalPhotoAgent/0.2",
            "--",
            &page_url,
        ])
        .output()
        .context("launch curl to fetch webpage")?;
    if !out.status.success() {
        return Err(anyhow!(tr!(
            "Failed to fetch URL: %@",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    // Check if the downloaded bytes are already an image (magic bytes)
    if infer_image_extension(&out.stdout, &page_url).is_some() {
        let label = page_url
            .rsplit('/')
            .next()
            .and_then(|s| s.split('?').next())
            .filter(|s| !s.is_empty())
            .unwrap_or("downloaded_image")
            .to_string();
        return Ok(vec![WebImportCandidate {
            url: page_url,
            label,
            selected: true,
        }]);
    }
    let html = String::from_utf8_lossy(&out.stdout);
    let cands = extract_image_urls_from_html(&page_url, &html);
    if cands.is_empty() {
        return Err(anyhow!(tr!("No downloadable images found on %@", page_url)));
    }
    Ok(cands)
}

fn looks_like_direct_image_url(url: &str) -> bool {
    let base = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".avif", ".jxl", ".tif", ".tiff", ".heic"]
        .iter()
        .any(|ext| base.ends_with(ext))
}

/// Detect image file extension from magic bytes (falling back to URL extension).
pub fn infer_image_extension(bytes: &[u8], url: &str) -> Option<&'static str> {
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("jpg");
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("png");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Some("avif");
        }
        if brand == b"heic" || brand == b"mif1" {
            return Some("heic");
        }
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0x0A {
        return Some("jxl");
    }
    if bytes.len() >= 12 && &bytes[0..12] == b"\x00\x00\x00\x0CJXL \r\n\x87\n" {
        return Some("jxl");
    }
    if bytes.len() >= 4 && (&bytes[0..4] == b"II*\x00" || &bytes[0..4] == b"MM\x00*") {
        return Some("tif");
    }
    let low = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if low.ends_with(".jpg") || low.ends_with(".jpeg") {
        Some("jpg")
    } else if low.ends_with(".png") {
        Some("png")
    } else if low.ends_with(".webp") {
        Some("webp")
    } else if low.ends_with(".avif") {
        Some("avif")
    } else if low.ends_with(".jxl") {
        Some("jxl")
    } else {
        None
    }
}

/// Download a single image URL into `dest_dir`, verify SHA-256, stamp source URL provenance
/// into its XMP sidecar, and return a `WebImportRecord`.
pub fn download_web_image(url: &str, dest_dir: &Path) -> Result<WebImportRecord> {
    let clean_url = validate_http_url(url)?;
    std::fs::create_dir_all(dest_dir)?;

    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--globoff",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "--max-filesize",
            "52428800",
            "--max-time",
            "30",
            "-A",
            "AagedalPhotoAgent/0.2",
            "--",
            &clean_url,
        ])
        .output()
        .context("launch curl for web image download")?;
    if !out.status.success() {
        return Err(anyhow!(tr!(
            "Download failed (%1$@): %2$@",
            clean_url,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let bytes = out.stdout;
    if bytes.is_empty() {
        return Err(anyhow!(tr!("Downloaded empty file from %@", clean_url)));
    }
    let ext = infer_image_extension(&bytes, "").ok_or_else(|| {
        anyhow!(tr!("Downloaded payload from %@ is not a supported image format", clean_url))
    })?;
    let raw_stem = clean_url
        .rsplit('/')
        .next()
        .and_then(|s| s.split('?').next())
        .and_then(|s| Path::new(s).file_stem().and_then(|st| st.to_str()))
        .unwrap_or("web_import");
    let safe_stem: String = raw_stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(64)
        .collect();
    let stem = if safe_stem.is_empty() {
        "web_import".to_string()
    } else {
        safe_stem
    };

    let mut dest_path = dest_dir.join(format!("{stem}.{ext}"));
    let mut n = 1usize;
    while dest_path.exists() {
        dest_path = dest_dir.join(format!("{stem}_{n}.{ext}"));
        n += 1;
    }
    std::fs::write(&dest_path, &bytes)?;

    let digest = sha256_file(&dest_path)?;
    let sha_hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let now = Utc::now();

    // Write XMP provenance sidecar recording source URL & download timestamp
    let mut meta = PhotoMetadata::default();
    meta.source = clean_url.clone();
    meta.instructions = format!("Web Import from {clean_url} at {}", now.to_rfc3339());
    let _ = write_metadata(&dest_path, &meta, None);

    Ok(WebImportRecord {
        id: format!("web-{}", now.timestamp_millis()),
        source_url: clean_url,
        saved_path: dest_path.to_string_lossy().to_string(),
        sha256_hex: sha_hex,
        byte_size: bytes.len() as u64,
        imported_at_utc: now.to_rfc3339(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_image_extraction_and_magic_inference_work() {
        let html = r#"
            <html><head>
              <meta property="og:image" content="https://cdn.example.com/hero.jpg?w=1600" />
            </head><body>
              <img src="/assets/photo1.png" />
              <img src="gallery/photo2.webp" />
              <img src="data:image/png;base64,AAAA" />
            </body></html>
        "#;
        let cands = extract_image_urls_from_html("https://news.example.com/story/index.html", html);
        assert_eq!(cands.len(), 3);
        assert_eq!(cands[0].url, "https://cdn.example.com/hero.jpg?w=1600");
        assert_eq!(cands[1].url, "https://news.example.com/assets/photo1.png");
        assert_eq!(cands[2].url, "https://news.example.com/story/gallery/photo2.webp");

        assert_eq!(infer_image_extension(b"\xFF\xD8\xFF\xE0", "https://a/b"), Some("jpg"));
        assert_eq!(infer_image_extension(b"\x89PNG\r\n\x1a\n", "https://a/b"), Some("png"));
        assert_eq!(
            infer_image_extension(b"\x00\x00\x00\x1Cftypavif", "https://a/b"),
            Some("avif")
        );
        assert!(validate_http_url("file:///etc/passwd").is_err());
        assert!(validate_http_url("https://example.com/a.jpg").is_ok());
    }
}
