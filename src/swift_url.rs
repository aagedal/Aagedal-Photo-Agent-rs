//! File URLs as Foundation writes them (`URL(fileURLWithPath:).absoluteString`), used for the
//! `folderURL` / `imageURL` strings in SwiftUI's per-folder JSON (`match_roster.json`,
//! `face_data.json`).
//!
//! Foundation builds file URLs from the path's file-system representation, which on macOS is
//! NFD (decomposed), then percent-encodes everything outside RFC 3986's path characters:
//! `/Users/x/Håndball 1.jpg` → `file:///Users/x/Ha%CC%8Andball%201.jpg`. Directories end in `/`.

use std::path::{Path, PathBuf};

/// `true` for bytes Foundation leaves unescaped in a file URL path.
fn is_path_allowed(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/".contains(&b)
}

/// `file://` URL string for an absolute path, NFD on macOS, `/`-terminated for directories.
pub fn file_url_string(path: &Path, is_dir: bool) -> String {
    let raw = path.to_string_lossy();
    let decomposed = normalize(&raw, Form::Nfd);
    let mut out = String::with_capacity(decomposed.len() + 8);
    out.push_str("file://");
    for b in decomposed.bytes() {
        if is_path_allowed(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    if is_dir && !out.ends_with('/') {
        out.push('/');
    }
    out
}

/// The path of a `file://` URL string (percent-decoded), or `None` for other schemes.
pub fn path_from_file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?, 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let mut text = String::from_utf8(out).ok()?;
    if text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    Some(PathBuf::from(text))
}

/// Unicode-normalization-insensitive comparison key for a path (NFC). Paths in SwiftUI's
/// files are NFD while paths the Rust app sees may be NFC; macOS file systems treat both alike.
pub fn path_key(path: &Path) -> String {
    normalize(&path.to_string_lossy(), Form::Nfc)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Nfc,
    Nfd,
}

/// Unicode normalization through CoreFoundation on macOS. Elsewhere the text is returned
/// unchanged (no normalization tables without a dependency).
pub fn normalize(s: &str, form: Form) -> String {
    if s.is_ascii() {
        return s.to_string();
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(n) = cf_transform(s, form, false) {
            return n;
        }
    }
    let _ = form;
    s.to_string()
}

/// NFC + `lowercased(with: en_US_POSIX)`, SwiftUI's reservation-key normalization.
pub fn nfc_lowercase(s: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        if let Some(n) = cf_transform(s, Form::Nfc, true) {
            return n;
        }
    }
    s.to_lowercase()
}

#[cfg(target_os = "macos")]
fn cf_transform(s: &str, form: Form, lowercase: bool) -> Option<String> {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use core_foundation_sys::locale::CFLocaleCreate;
    use core_foundation_sys::string::{
        CFStringCreateMutableCopy, CFStringLowercase, CFStringNormalize,
        kCFStringNormalizationFormC, kCFStringNormalizationFormD,
    };
    unsafe {
        let source = CFString::new(s);
        let mutable = CFStringCreateMutableCopy(std::ptr::null(), 0, source.as_concrete_TypeRef());
        if mutable.is_null() {
            return None;
        }
        CFStringNormalize(
            mutable,
            match form {
                Form::Nfc => kCFStringNormalizationFormC,
                Form::Nfd => kCFStringNormalizationFormD,
            },
        );
        if lowercase {
            let locale_id = CFString::new("en_US_POSIX");
            let locale = CFLocaleCreate(std::ptr::null(), locale_id.as_concrete_TypeRef());
            CFStringLowercase(mutable, locale);
            if !locale.is_null() {
                core_foundation_sys::base::CFRelease(locale as _);
            }
        }
        Some(CFString::wrap_under_create_rule(mutable as _).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_match_foundation_spelling() {
        let url = file_url_string(Path::new("/Users/x/Kristin_H\u{e5}ndball"), true);
        if cfg!(target_os = "macos") {
            assert_eq!(url, "file:///Users/x/Kristin_Ha%CC%8Andball/");
        }
        let photo = file_url_string(
            Path::new("/Users/x/EM 2026 kvinner, Montenegro-Norge-1.jpg"),
            false,
        );
        assert_eq!(photo, "file:///Users/x/EM%202026%20kvinner,%20Montenegro-Norge-1.jpg");
        assert_eq!(
            path_from_file_url("file:///Users/x/Kristin_Ha%CC%8Andball/").unwrap(),
            PathBuf::from("/Users/x/Kristin_Ha\u{30a}ndball")
        );
        assert_eq!(
            path_from_file_url(&photo).unwrap(),
            PathBuf::from("/Users/x/EM 2026 kvinner, Montenegro-Norge-1.jpg")
        );
        assert!(path_from_file_url("https://example.com/").is_none());
    }

    #[test]
    fn path_keys_ignore_normalization() {
        if cfg!(target_os = "macos") {
            assert_eq!(
                path_key(Path::new("/a/Ha\u{30a}ndball")),
                path_key(Path::new("/a/H\u{e5}ndball"))
            );
        }
        assert_eq!(nfc_lowercase("/X/Ha\u{30a}ndball"), if cfg!(target_os = "macos") { "/x/h\u{e5}ndball".to_string() } else { "/x/ha\u{30a}ndball".to_string() });
    }
}
