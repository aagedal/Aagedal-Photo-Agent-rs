//! What's New, after SwiftUI's `WhatsNewPresentation` and `WhatsNewContent`
//! (Views/WhatsNewView.swift): shown once per major release, only to people upgrading from an
//! earlier version. A fresh install records the release as seen without showing it.
//!
//! The seen release lives under SwiftUI's own key, `whatsNew.seenRelease`, so whichever app
//! shows it first, the other one doesn't show it again.

use crate::swift_defaults::SwiftDefaults;

/// SwiftUI `WhatsNewPresentation.currentRelease`.
pub const CURRENT_RELEASE: &str = "3.0";
/// SwiftUI `WhatsNewPresentation.seenReleaseKey` (local, not synced).
pub const SEEN_RELEASE_KEY: &str = crate::swift_settings::keys::WHATS_NEW_SEEN_RELEASE;
pub const FEATURE_GUIDE_URL: &str =
    "https://github.com/aagedal/Aagedal-Photo-Agent/blob/main/docs/feature-help-3.0.md";
pub const LIMITATIONS_URL: &str =
    "https://github.com/aagedal/Aagedal-Photo-Agent/blob/main/docs/limitations-3.0.md";

/// SwiftUI `MetadataFieldID.earlierInstallationKeys`: any of them means an earlier version ran.
const EARLIER_INSTALLATION_KEYS: [&str; 4] =
    ["recentFolders", "favoriteFolders", "thumbnailScale", "thumbnailSortOrder"];

pub const TITLE: &str = "What's New in Photo Agent 3.0";

/// SwiftUI `WhatsNewContent.items`: (title, detail). SwiftUI's Description Assistant item
/// shows only while the assistant is available, so it's left out until 3.1
/// ([`crate::ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE`]).
pub const ITEMS: [(&str, &str); 8] = [
    (
        "Your language",
        "Photo Agent now speaks Norwegian, German, French, Spanish and Chinese. Metadata written to photos is never translated.",
    ),
    (
        "Face review",
        "Confirm names, possible matches and merges with the keyboard. Known People learns from your \"no\" answers.",
    ),
    (
        "Teams and matches",
        "Keep team sheets in a Teams library, set up a match in a few clicks and get players suggested from shirt numbers.",
    ),
    ("Caption Workspace", "Work through a folder field by field with checks, Save & Next and Copy Previous."),
    ("Voice memos", "Sony voice memos stay with their photos, play in Caption and can be transcribed on this Mac."),
    ("Image Analysis", "Inspect pixels, metadata and content credentials, with map, timeline and PDF reports."),
    (
        "Compare and named versions",
        "Compare two photos side by side and keep alternative Develop versions of a photo.",
    ),
    ("Batch Rename", "Reusable rename recipes that keep RAW+JPEG pairs, sidecars and voice memos together."),
];

/// SwiftUI `WhatsNewContent.changes` ("Changes from 2.x").
pub const CHANGES: [&str; 6] = [
    "Face scans default to Fast. Choose Thorough in Settings ▸ Face Recognition for small or turned faces.",
    "Develop Save writes to the Export Location folder (for example Edited_JPEG) and never overwrites a file.",
    "SFTP never worked. Existing SFTP servers are flagged with a one-click switch to FTPS.",
    "Choose which metadata fields show, and in what order, in Settings ▸ Metadata.",
    "Colour labels are written with Photo Mechanic's names (Red, Yellow …). If you use Adobe Bridge, choose its names in Settings ▸ Metadata ▸ General ▸ Color Labels.",
    "If you sync through iCloud, update every Mac to 3.0.",
];

/// SwiftUI `decideAtLaunch`: true when What's New should show. Must run at launch before this
/// run writes folder history or thumbnail settings (the signs of an earlier installation). A
/// fresh install is marked as seen.
pub fn decide_at_launch(store: &SwiftDefaults) -> bool {
    if store.string(SEEN_RELEASE_KEY).as_deref() == Some(CURRENT_RELEASE) {
        return false;
    }
    let upgraded = EARLIER_INSTALLATION_KEYS.iter().any(|k| store.get(k).is_some());
    if !upgraded {
        mark_seen(store);
    }
    upgraded
}

/// SwiftUI `markSeen`.
pub fn mark_seen(store: &SwiftDefaults) {
    if let Err(e) = store.set_string(SEEN_RELEASE_KEY, CURRENT_RELEASE) {
        eprintln!("[whats-new] could not record the seen release: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> SwiftDefaults {
        let dir = std::env::temp_dir().join(format!("apa-whats-new-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        SwiftDefaults::json_file(dir.join("defaults.json"))
    }

    #[test]
    fn fresh_installs_skip_it_and_upgrades_see_it_once() {
        let fresh = store("fresh");
        assert!(!decide_at_launch(&fresh));
        assert_eq!(fresh.string(SEEN_RELEASE_KEY).as_deref(), Some(CURRENT_RELEASE));

        let upgraded = store("upgraded");
        upgraded.set_float("thumbnailScale", 1.2).unwrap();
        assert!(decide_at_launch(&upgraded));
        // Not marked until shown.
        assert!(decide_at_launch(&upgraded));
        mark_seen(&upgraded);
        assert!(!decide_at_launch(&upgraded));

        let seen_in_swiftui = store("seen");
        seen_in_swiftui.set_string(SEEN_RELEASE_KEY, "3.0").unwrap();
        seen_in_swiftui.set_float("thumbnailScale", 1.0).unwrap();
        assert!(!decide_at_launch(&seen_in_swiftui));
    }
}
