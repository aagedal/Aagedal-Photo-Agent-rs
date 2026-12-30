//! File › Open Recent, stored like SwiftUI's `RecentFoldersStore`: the `recentFolders` key holds
//! JSON `[{id, url, name, bookmarkData?}]`, most recent first, at most ten, one entry per folder.
//!
//! Rust cannot create security-scoped bookmarks, so a folder it adds has no `bookmarkData`
//! (SwiftUI reads that as an entry from an older version); an existing bookmark is kept.

use crate::swift_defaults::{DefaultsValue, SwiftDefaults};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const STORAGE_KEY: &str = "recentFolders";
const MAX_COUNT: usize = 10;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentFolder {
    pub id: String,
    /// A `file://` URL string, as Swift's `JSONEncoder` writes `URL`.
    pub url: String,
    pub name: String,
    #[serde(rename = "bookmarkData", default, skip_serializing_if = "Option::is_none")]
    pub bookmark_data: Option<serde_json::Value>,
}

impl RecentFolder {
    pub fn path(&self) -> Option<PathBuf> {
        path_from_file_url(&self.url)
    }
}

/// Swift `URL(fileURLWithPath:isDirectory: true).absoluteString`.
pub fn file_url_for_directory(path: &Path) -> String {
    let mut s = path.to_string_lossy().into_owned();
    if !s.ends_with('/') {
        s.push('/');
    }
    let mut out = String::from("file://");
    for b in s.bytes() {
        let allowed = b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/".contains(&b);
        if allowed {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn path_from_file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%' && i + 2 < bytes.len())
            .then(|| std::str::from_utf8(&bytes[i + 1..i + 3]).ok())
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        if let Some(v) = hex {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let mut s = String::from_utf8(out).ok()?;
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    Some(PathBuf::from(s))
}

fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// The stored list, repaired like SwiftUI's `sanitized`: one entry per folder, at most ten.
pub fn load(defaults: &SwiftDefaults) -> Vec<RecentFolder> {
    let Some(data) = defaults.data(STORAGE_KEY) else {
        return Vec::new();
    };
    let decoded: Vec<RecentFolder> = serde_json::from_slice(&data).unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for folder in decoded {
        let Some(path) = folder.path() else {
            continue;
        };
        let path = normalized(&path);
        if !seen.insert(path.clone()) {
            continue;
        }
        out.push(RecentFolder {
            url: file_url_for_directory(&path),
            name: folder_name(&path),
            ..folder
        });
        if out.len() == MAX_COUNT {
            break;
        }
    }
    out
}

fn save(defaults: &SwiftDefaults, folders: &[RecentFolder]) {
    match serde_json::to_vec(folders) {
        Ok(bytes) => {
            if let Err(e) = defaults.set(STORAGE_KEY, Some(DefaultsValue::data(bytes))) {
                eprintln!("Failed to save recent folders: {e:#}");
            }
        }
        Err(e) => eprintln!("Failed to encode recent folders: {e}"),
    }
}

/// Moves `path` to the top of Open Recent.
pub fn track(defaults: &SwiftDefaults, path: &Path) {
    let path = normalized(path);
    let mut folders = load(defaults);
    let existing = folders.iter().position(|f| f.path().as_deref() == Some(path.as_path()));
    let bookmark = existing.and_then(|i| folders[i].bookmark_data.clone());
    if existing == Some(0) {
        return;
    }
    if let Some(i) = existing {
        folders.remove(i);
    }
    folders.insert(
        0,
        RecentFolder {
            id: crate::swift_lists::new_uuid_string(),
            url: file_url_for_directory(&path),
            name: folder_name(&path),
            bookmark_data: bookmark,
        },
    );
    folders.truncate(MAX_COUNT);
    save(defaults, &folders);
}

pub fn clear(defaults: &SwiftDefaults) {
    save(defaults, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> SwiftDefaults {
        let dir = std::env::temp_dir().join(format!(
            "apa-recent-folders-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        SwiftDefaults::json_file(dir.join("prefs.json"))
    }

    #[test]
    fn urls_round_trip_like_foundation() {
        let path = Path::new("/Users/me/Pictures/Kristin Håndball");
        let url = file_url_for_directory(path);
        assert_eq!(url, "file:///Users/me/Pictures/Kristin%20H%C3%A5ndball/");
        assert_eq!(path_from_file_url(&url).unwrap(), path);
    }

    #[test]
    fn track_dedupes_keeps_bookmarks_and_caps_at_ten() {
        let defaults = store();
        let swift = serde_json::json!([
            {"id": "A1", "url": "file:///photos/a/", "name": "a", "bookmarkData": "Ym9vaw=="},
            {"id": "B1", "url": "file:///photos/b/", "name": "b"},
            {"id": "A2", "url": "file:///photos/./a", "name": "stale"}
        ]);
        defaults
            .set(STORAGE_KEY, Some(DefaultsValue::data(serde_json::to_vec(&swift).unwrap())))
            .unwrap();
        let loaded = load(&defaults);
        assert_eq!(loaded.len(), 2, "the second spelling of /photos/a is a duplicate");

        track(&defaults, Path::new("/photos/b"));
        track(&defaults, Path::new("/photos/a/"));
        let after = load(&defaults);
        assert_eq!(after[0].name, "a");
        assert_eq!(after[0].bookmark_data, Some(serde_json::json!("Ym9vaw==")));
        assert_eq!(after[1].name, "b");

        for i in 0..12 {
            track(&defaults, &PathBuf::from(format!("/photos/n{i}")));
        }
        let capped = load(&defaults);
        assert_eq!(capped.len(), 10);
        assert_eq!(capped[0].name, "n11");

        clear(&defaults);
        assert!(load(&defaults).is_empty());
    }
}
