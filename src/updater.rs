//! Check for Updates: reads a Sparkle-format appcast, compares its newest item with the running
//! version, and offers the download for this OS and CPU. It never installs anything itself.
//!
//! SwiftUI uses Sparkle (`SparkleUpdaterService`, `SUFeedURL`, `SUEnableAutomaticChecks` in its
//! Info.plist, Settings › Updates, "Check for Updates…" after About in the app menu). Sparkle
//! verifies EdDSA signatures and replaces the app bundle; this app only shows the release and
//! opens the download in the browser, so the user installs it the way they installed this one.
//!
//! ## Appcast scheme (see `appcast.xml` and `docs/releasing.md`)
//!
//! A standard Sparkle RSS feed. Per `<item>`:
//! - `sparkle:shortVersionString` is compared with `CARGO_PKG_VERSION` (falls back to
//!   `sparkle:version`). Dotted numbers compare numerically; a pre-release suffix
//!   (`3.5.0-beta.2`) sorts before the release.
//! - `sparkle:channel` (`beta`): such items are offered only to pre-release builds, like
//!   SwiftUI's `allowedChannels(forReleaseVersion:)`.
//! - `sparkle:minimumSystemVersion` is ignored (it is a macOS version).
//! - `<description>` (HTML, usually CDATA) holds the release notes; `sparkle:releaseNotesLink` and
//!   `<link>` point at a release page.
//! - One `<enclosure>` per download. `sparkle:os` is Sparkle's own attribute (`macos`, `windows`;
//!   this app adds `linux`); a missing `sparkle:os` means macOS, as in Sparkle. The CPU is the
//!   custom attribute `apa:arch` in [`NS_APA`]: `aarch64`, `x86_64` or `universal` (missing =
//!   universal).
//!
//! When no enclosure fits this OS and CPU, the release page (`sparkle:releaseNotesLink`, else
//! `<link>`, else [`RELEASES_URL`]) is offered instead.
//!
//! ## Preferences
//!
//! Like Sparkle, the automatic-check switch and interval live in the app's preferences under
//! Sparkle's keys (`SUEnableAutomaticChecks`, `SUScheduledCheckInterval`), shared with SwiftUI's
//! Settings › Updates. The last check time and a skipped version are this app's own
//! (`rust-state/updates.json`): they refer to this app's feed, not SwiftUI's.

use std::cmp::Ordering;
use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::swift_defaults::SwiftDefaults;
use crate::swift_layers::{XNode, parse_dom};

/// The appcast this app reads (the Rust repository's, not SwiftUI's `SUFeedURL`).
pub const APPCAST_URL: &str =
    "https://raw.githubusercontent.com/aagedal/Aagedal-Photo-Agent-rs/main/appcast.xml";
/// Offered when an item has no download for this platform and no link of its own.
pub const RELEASES_URL: &str = "https://github.com/aagedal/Aagedal-Photo-Agent-rs/releases";

pub const NS_SPARKLE: &str = "http://www.andymatuschak.org/xml-namespaces/sparkle";
/// Namespace of this app's appcast extensions (`apa:arch`).
pub const NS_APA: &str = "https://github.com/aagedal/Aagedal-Photo-Agent-rs/appcast";

/// Sparkle's user-default keys (`SUUpdater` / `SPUUpdaterSettings`).
pub const KEY_AUTOMATIC_CHECKS: &str = "SUEnableAutomaticChecks";
pub const KEY_CHECK_INTERVAL: &str = "SUScheduledCheckInterval";

pub const DAY: u64 = 24 * 60 * 60;
/// SwiftUI's Settings › Updates "Check frequency" choices: Daily, Weekly, Monthly.
pub const CHECK_INTERVALS: [(u64, &str); 3] =
    [(DAY, "Daily"), (7 * DAY, "Weekly"), (30 * DAY, "Monthly")];

/// The running version.
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

// ---------------------------------------------------------------------------
// Appcast
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enclosure {
    pub url: String,
    /// `sparkle:os`, lowercased; `macos` when missing.
    pub os: String,
    /// `apa:arch`, lowercased; `universal` when missing.
    pub arch: String,
    pub length: Option<u64>,
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppcastItem {
    pub title: String,
    /// `sparkle:version` (Sparkle's build number).
    pub version: Option<String>,
    /// `sparkle:shortVersionString` (the marketing version).
    pub short_version: Option<String>,
    pub channel: Option<String>,
    /// `<description>`, HTML.
    pub release_notes_html: String,
    pub release_notes_link: Option<String>,
    pub link: Option<String>,
    pub pub_date: Option<String>,
    pub enclosures: Vec<Enclosure>,
}

impl AppcastItem {
    /// The version compared with [`current_version`] and shown to the user.
    pub fn display_version(&self) -> Option<&str> {
        self.short_version
            .as_deref()
            .or(self.version.as_deref())
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    /// The release page: `sparkle:releaseNotesLink`, else `<link>`.
    pub fn release_page(&self) -> Option<&str> {
        self.release_notes_link
            .as_deref()
            .or(self.link.as_deref())
            .filter(|u| is_http_url(u))
    }
}

fn is_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

fn attr<'a>(node: &'a XNode, uri: &str, local: &str) -> Option<&'a str> {
    node.attrs
        .iter()
        .find(|(u, l, _, _)| u == uri && l == local)
        .map(|(_, _, _, v)| v.as_str())
}

fn child_text(node: &XNode, uri: &str, local: &str) -> Option<String> {
    node.children
        .iter()
        .find(|c| c.is(uri, local))
        .map(|c| c.text.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// The items of a Sparkle appcast, in feed order.
pub fn parse_appcast(xml: &str) -> Result<Vec<AppcastItem>> {
    let root = parse_dom(xml).ok_or_else(|| anyhow!(tr!("The update feed isn't valid XML.")))?;
    if root.local != "rss" {
        return Err(anyhow!(tr!("The update feed isn't an RSS appcast.")));
    }
    let channel = root
        .children
        .iter()
        .find(|c| c.uri.is_empty() && c.local == "channel")
        .ok_or_else(|| anyhow!(tr!("The update feed has no channel.")))?;
    let mut items = Vec::new();
    for node in channel.children.iter().filter(|c| c.uri.is_empty() && c.local == "item") {
        let mut item = AppcastItem {
            title: child_text(node, "", "title").unwrap_or_default(),
            version: child_text(node, NS_SPARKLE, "version"),
            short_version: child_text(node, NS_SPARKLE, "shortVersionString"),
            channel: child_text(node, NS_SPARKLE, "channel"),
            release_notes_html: child_text(node, "", "description").unwrap_or_default(),
            release_notes_link: child_text(node, NS_SPARKLE, "releaseNotesLink"),
            link: child_text(node, "", "link"),
            pub_date: child_text(node, "", "pubDate"),
            enclosures: Vec::new(),
        };
        for enc in node.children.iter().filter(|c| c.uri.is_empty() && c.local == "enclosure") {
            // Sparkle also accepts the version attributes on the enclosure (older feeds).
            if item.version.is_none() {
                item.version = attr(enc, NS_SPARKLE, "version").map(str::to_string);
            }
            if item.short_version.is_none() {
                item.short_version = attr(enc, NS_SPARKLE, "shortVersionString").map(str::to_string);
            }
            let Some(url) = attr(enc, "", "url").map(str::trim).filter(|u| is_http_url(u)) else {
                continue;
            };
            item.enclosures.push(Enclosure {
                url: url.to_string(),
                os: attr(enc, NS_SPARKLE, "os").unwrap_or("macos").trim().to_ascii_lowercase(),
                arch: attr(enc, NS_APA, "arch").unwrap_or("universal").trim().to_ascii_lowercase(),
                length: attr(enc, "", "length").and_then(|l| l.trim().parse().ok()),
                mime_type: attr(enc, "", "type").map(str::to_string),
            });
        }
        items.push(item);
    }
    Ok(items)
}

// ---------------------------------------------------------------------------
// Versions
// ---------------------------------------------------------------------------

/// Splits `3.5.0-beta.2` into the release numbers and the pre-release part.
fn split_version(v: &str) -> (Vec<u64>, Option<&str>) {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let v = v.split('+').next().unwrap_or(v); // build metadata never orders
    let (release, pre) = match v.find(|c: char| c == '-' || c.is_ascii_alphabetic()) {
        Some(i) => (&v[..i], Some(v[i..].trim_start_matches('-'))),
        None => (v, None),
    };
    let nums = release
        .split('.')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u64>().unwrap_or(0))
        .collect();
    (nums, pre.filter(|p| !p.is_empty()))
}

/// Compares two versions: numbers numerically (`3.10` > `3.9`, `3.5` == `3.5.0`), and a
/// pre-release before its release (`3.5-beta.2` < `3.5`), pre-releases compared part by part.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let (an, ap) = split_version(a);
    let (bn, bp) = split_version(b);
    let len = an.len().max(bn.len());
    for i in 0..len {
        let x = an.get(i).copied().unwrap_or(0);
        let y = bn.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    match (ap, bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => {
            let xs: Vec<&str> = x.split(['.', '-']).collect();
            let ys: Vec<&str> = y.split(['.', '-']).collect();
            for i in 0..xs.len().max(ys.len()) {
                let (Some(p), Some(q)) = (xs.get(i), ys.get(i)) else {
                    return xs.len().cmp(&ys.len());
                };
                let ord = match (p.parse::<u64>(), q.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => p.to_ascii_lowercase().cmp(&q.to_ascii_lowercase()),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            Ordering::Equal
        }
    }
}

/// SwiftUI `allowedChannels(forReleaseVersion:)`: beta and release-candidate builds also see
/// the `beta` channel.
pub fn is_prerelease(version: &str) -> bool {
    split_version(version).1.is_some()
}

// ---------------------------------------------------------------------------
// Choosing the update
// ---------------------------------------------------------------------------

/// The OS and CPU an enclosure must match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    pub os: &'static str,
    pub arch: &'static str,
}

impl Platform {
    pub fn current() -> Self {
        let os = if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else {
            "linux"
        };
        let arch = if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else if cfg!(target_arch = "x86_64") {
            "x86_64"
        } else {
            std::env::consts::ARCH
        };
        Self { os, arch }
    }

    fn os_matches(self, os: &str) -> bool {
        os == self.os || (self.os == "macos" && matches!(os, "osx" | "mac" | "darwin"))
    }

    fn arch_matches(self, arch: &str) -> bool {
        arch == self.arch
            || matches!(arch, "universal" | "any" | "")
            || (self.arch == "aarch64" && arch == "arm64")
            || (self.arch == "x86_64" && matches!(arch, "x64" | "amd64" | "intel"))
    }
}

/// The download for `platform`: an exact CPU match first, then a universal build.
pub fn enclosure_for(item: &AppcastItem, platform: Platform) -> Option<&Enclosure> {
    let fits: Vec<&Enclosure> = item
        .enclosures
        .iter()
        .filter(|e| platform.os_matches(&e.os) && platform.arch_matches(&e.arch))
        .collect();
    fits.iter()
        .find(|e| e.arch == platform.arch)
        .or_else(|| fits.first())
        .copied()
}

/// A newer release than the running one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub title: String,
    /// The release notes as plain text.
    pub notes: String,
    /// The enclosure for this platform, else the release page.
    pub download_url: String,
    /// True when `download_url` is the file itself (not a release page).
    pub is_direct_download: bool,
    pub release_page: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate,
    Available(AvailableUpdate),
    /// The newest release is the version the user chose to skip (only for automatic checks).
    Skipped(String),
}

/// The newest item this build may install, compared with `current`.
///
/// `skipped` is only honoured for automatic checks; "Check for Updates…" always shows the
/// newest release, as Sparkle does.
pub fn evaluate(
    items: &[AppcastItem],
    current: &str,
    platform: Platform,
    skipped: Option<&str>,
    manual: bool,
) -> CheckOutcome {
    let allow_beta = is_prerelease(current);
    let newest = items
        .iter()
        .filter(|i| match i.channel.as_deref().map(str::trim) {
            None | Some("") => true,
            Some(c) => allow_beta && c.eq_ignore_ascii_case("beta"),
        })
        .filter(|i| i.display_version().is_some())
        .max_by(|a, b| {
            compare_versions(a.display_version().unwrap_or("0"), b.display_version().unwrap_or("0"))
        });
    let Some(item) = newest else {
        return CheckOutcome::UpToDate;
    };
    let version = item.display_version().unwrap_or_default().to_string();
    if compare_versions(&version, current) != Ordering::Greater {
        return CheckOutcome::UpToDate;
    }
    if !manual && skipped.is_some_and(|s| compare_versions(s, &version) == Ordering::Equal) {
        return CheckOutcome::Skipped(version);
    }
    let release_page = item.release_page().map(str::to_string);
    let (download_url, is_direct_download) = match enclosure_for(item, platform) {
        Some(e) => (e.url.clone(), true),
        None => (release_page.clone().unwrap_or_else(|| RELEASES_URL.to_string()), false),
    };
    CheckOutcome::Available(AvailableUpdate {
        title: if item.title.trim().is_empty() {
            format!("Aagedal Photo Agent {version}")
        } else {
            item.title.trim().to_string()
        },
        version,
        notes: html_to_text(&item.release_notes_html),
        download_url,
        is_direct_download,
        release_page,
    })
}

/// Release notes HTML as plain text: block tags become line breaks, `<li>` a bullet, other tags
/// are dropped and entities decoded.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = &rest[start..];
            break;
        };
        let tag = rest[start + 1..start + end].trim().to_ascii_lowercase();
        let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or("");
        match name {
            "li" if !tag.starts_with('/') => out.push_str("\n• "),
            "li" => {}
            "br" | "p" | "div" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "tr" => {
                out.push('\n')
            }
            _ => {}
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    // Collapse runs of blank lines and trim each line.
    let mut lines: Vec<String> = Vec::new();
    for line in decoded.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")) {
        if line.is_empty() && lines.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        lines.push(line);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// Preferences and state
// ---------------------------------------------------------------------------

/// SwiftUI's Settings › Updates: Sparkle's switch (default on, `SUEnableAutomaticChecks` in
/// SwiftUI's Info.plist) and interval (default one day).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdatePrefs {
    pub automatic_checks: bool,
    pub interval_secs: u64,
}

impl UpdatePrefs {
    pub fn load(defaults: &SwiftDefaults) -> Self {
        Self {
            automatic_checks: defaults.bool(KEY_AUTOMATIC_CHECKS).unwrap_or(true),
            interval_secs: defaults
                .float(KEY_CHECK_INTERVAL)
                .filter(|s| s.is_finite() && *s > 0.0)
                .map(|s| s as u64)
                .unwrap_or(DAY),
        }
    }

    pub fn set_automatic_checks(defaults: &SwiftDefaults, on: bool) -> Result<()> {
        defaults.set_bool(KEY_AUTOMATIC_CHECKS, on)
    }

    pub fn set_interval(defaults: &SwiftDefaults, secs: u64) -> Result<()> {
        defaults.set_float(KEY_CHECK_INTERVAL, secs as f64)
    }

    /// The interval actually used: at most one automatic check a day.
    pub fn effective_interval(self) -> u64 {
        self.interval_secs.max(DAY)
    }
}

/// This app's own update state (`rust-state/updates.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateState {
    /// Unix seconds of the last completed check.
    pub last_check: Option<u64>,
    /// The version the user chose "Skip This Version" for.
    pub skipped_version: Option<String>,
}

impl UpdateState {
    fn path() -> PathBuf {
        crate::app_paths::rust_state_dir().join("updates.json")
    }

    pub fn load() -> Self {
        std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match serde_json::to_vec_pretty(self) {
            Ok(bytes) => {
                if let Err(err) = crate::swift_codable::write_atomic(&path, &bytes) {
                    eprintln!("Could not save the update check state: {err}");
                }
            }
            Err(err) => eprintln!("Could not encode the update check state: {err}"),
        }
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Whether the launch check should run now.
pub fn automatic_check_due(prefs: UpdatePrefs, state: &UpdateState, now: u64) -> bool {
    prefs.automatic_checks
        && state
            .last_check
            .is_none_or(|last| now.saturating_sub(last) >= prefs.effective_interval())
}

// ---------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------

/// Downloads the appcast with `curl`, the HTTP client the rest of the app uses.
pub fn fetch_appcast(url: &str) -> Result<String> {
    let out = std::process::Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-filesize",
            "2097152",
            "--max-time",
            "20",
            "-A",
            concat!("AagedalPhotoAgent/", env!("CARGO_PKG_VERSION")),
            "--",
            url,
        ])
        .output()
        .context(tr!("Couldn't start curl to check for updates"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(anyhow!(if err.is_empty() {
            tr!("The update feed couldn't be downloaded.").to_string()
        } else {
            tr!("The update feed couldn't be downloaded (%@).", err)
        }));
    }
    String::from_utf8(out.stdout).map_err(|_| anyhow!(tr!("The update feed isn't UTF-8 text.")))
}

/// Fetches the feed and evaluates it for this build. Blocking; run it off the main thread.
pub fn check(manual: bool) -> Result<CheckOutcome> {
    let xml = fetch_appcast(APPCAST_URL)?;
    let items = parse_appcast(&xml)?;
    let mut state = UpdateState::load();
    let outcome = evaluate(
        &items,
        current_version(),
        Platform::current(),
        state.skipped_version.as_deref(),
        manual,
    );
    state.last_check = Some(now_secs());
    state.save();
    Ok(outcome)
}

// ---------------------------------------------------------------------------
// UI: "Check for Updates…", the launch check and the update dialog
// ---------------------------------------------------------------------------

static CHECK_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// "Check for Updates…": always reports the result, even "You're up to date!".
pub fn check_for_updates(cx: &mut gpui::App) {
    start_check(true, cx);
}

/// On launch: checks in the background when automatic checks are on and the last check is at
/// least a day (or the chosen interval) old. Reports only a new, unskipped version.
pub fn schedule_launch_check(cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        // Let the main window open first; the dialog attaches to it.
        cx.background_executor().timer(std::time::Duration::from_secs(8)).await;
        let _ = cx.update(|cx| {
            let prefs = UpdatePrefs::load(crate::swift_defaults::shared());
            if automatic_check_due(prefs, &UpdateState::load(), now_secs()) {
                start_check(false, cx);
            }
        });
    })
    .detach();
}

fn start_check(manual: bool, cx: &mut gpui::App) {
    use std::sync::atomic::Ordering as AtomicOrdering;
    if CHECK_RUNNING.swap(true, AtomicOrdering::SeqCst) {
        return;
    }
    let task = cx.background_executor().spawn(async move { check(manual) });
    cx.spawn(async move |cx| {
        let result = task.await;
        CHECK_RUNNING.store(false, AtomicOrdering::SeqCst);
        let _ = cx.update(|cx| present(result, manual, cx));
    })
    .detach();
}

/// The window the dialog attaches to: the key window, else the main window.
fn dialog_window(cx: &gpui::App) -> Option<gpui::AnyWindowHandle> {
    cx.active_window().or_else(|| {
        cx.windows()
            .into_iter()
            .find(|w| w.downcast::<crate::app::PhotoApp>().is_some())
    })
}

/// The dialog text for an update: Sparkle's wording, then the release notes.
pub fn update_dialog_detail(update: &AvailableUpdate, current: &str) -> String {
    let mut detail = tr!(
        "Aagedal Photo Agent %1$@ is available—you have %2$@. Would you like to download it now?",
        update.version,
        current
    );
    if update.title.trim() != format!("Version {}", update.version) && !update.title.is_empty() {
        detail = format!("{}\n\n{detail}", update.title);
    }
    if !update.notes.is_empty() {
        let notes: String = if update.notes.chars().count() > 1200 {
            let cut: String = update.notes.chars().take(1200).collect();
            format!("{cut}…")
        } else {
            update.notes.clone()
        };
        detail.push_str("\n\n");
        detail.push_str(tr!("Release Notes:"));
        detail.push('\n');
        detail.push_str(&notes);
    }
    if !update.is_direct_download {
        detail.push_str("\n\n");
        detail.push_str(tr!(
            "There's no download for this computer in the update feed; Download opens the release page."
        ));
    }
    detail
}

fn present(result: Result<CheckOutcome>, manual: bool, cx: &mut gpui::App) {
    use gpui::{PromptButton, PromptLevel};
    let outcome = match result {
        Ok(outcome) => outcome,
        Err(err) => {
            eprintln!("[updates] check failed: {err:#}");
            if manual {
                prompt(
                    cx,
                    PromptLevel::Warning,
                    tr!("Update Error!").to_string(),
                    tr!(
                        "An error occurred in retrieving update information. Please try again later.\n\n%@",
                        err
                    ),
                    vec![PromptButton::ok(tr!("OK"))],
                    |_, _| {},
                );
            }
            return;
        }
    };
    match outcome {
        CheckOutcome::UpToDate => {
            if manual {
                prompt(
                    cx,
                    PromptLevel::Info,
                    tr!("You're up to date!").to_string(),
                    tr!(
                        "Aagedal Photo Agent %@ is currently the newest version available.",
                        current_version()
                    ),
                    vec![PromptButton::ok(tr!("OK"))],
                    |_, _| {},
                );
            }
        }
        CheckOutcome::Skipped(_) => {}
        CheckOutcome::Available(update) => {
            let detail = update_dialog_detail(&update, current_version());
            prompt(
                cx,
                PromptLevel::Info,
                tr!("A new version of Aagedal Photo Agent is available!").to_string(),
                detail,
                vec![
                    PromptButton::new(tr!("Download")),
                    PromptButton::new(tr!("Skip This Version")),
                    PromptButton::cancel(tr!("Remind Me Later")),
                ],
                move |answer, cx| match answer {
                    0 => {
                        cx.open_url(&update.download_url);
                        let mut state = UpdateState::load();
                        if state.skipped_version.take().is_some() {
                            state.save();
                        }
                    }
                    1 => {
                        let mut state = UpdateState::load();
                        state.skipped_version = Some(update.version.clone());
                        state.save();
                    }
                    _ => {}
                },
            );
        }
    }
}

fn prompt(
    cx: &mut gpui::App,
    level: gpui::PromptLevel,
    message: String,
    detail: String,
    buttons: Vec<gpui::PromptButton>,
    on_answer: impl FnOnce(usize, &mut gpui::App) + 'static,
) {
    let Some(handle) = dialog_window(cx) else {
        eprintln!("[updates] {message} {detail}");
        return;
    };
    let answer = handle.update(cx, |_, window, cx| {
        window.prompt(level, &message, Some(&detail), &buttons, cx)
    });
    let Ok(answer) = answer else {
        return;
    };
    cx.spawn(async move |cx| {
        if let Ok(choice) = answer.await {
            let _ = cx.update(|cx| on_answer(choice, cx));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"
     xmlns:apa="https://github.com/aagedal/Aagedal-Photo-Agent-rs/appcast"
     xmlns:dc="http://purl.org/dc/elements/1.1/">
  <channel>
    <title>Aagedal Photo Agent</title>
    <item>
      <title>Version 3.5</title>
      <pubDate>Thu, 01 Jan 2027 12:00:00 +0000</pubDate>
      <sparkle:version>350</sparkle:version>
      <sparkle:shortVersionString>3.5.0</sparkle:shortVersionString>
      <sparkle:releaseNotesLink>https://github.com/aagedal/Aagedal-Photo-Agent-rs/releases/tag/v3.5.0</sparkle:releaseNotesLink>
      <description><![CDATA[<h2>New</h2><ul><li>Faster &amp; better</li><li>Fixes</li></ul>]]></description>
      <enclosure url="https://example.com/apa-3.5.0-mac-arm64.dmg" sparkle:os="macos" apa:arch="aarch64" length="123" type="application/x-apple-diskimage"/>
      <enclosure url="https://example.com/apa-3.5.0-mac-x86_64.dmg" sparkle:os="macos" apa:arch="x86_64"/>
      <enclosure url="https://example.com/apa-3.5.0-windows.msi" sparkle:os="windows" apa:arch="x86_64"/>
      <enclosure url="https://example.com/apa-3.5.0-linux.tar.gz" sparkle:os="linux"/>
    </item>
    <item>
      <title>Version 3.6 beta 1</title>
      <sparkle:shortVersionString>3.6.0-beta.1</sparkle:shortVersionString>
      <sparkle:channel>beta</sparkle:channel>
      <enclosure url="https://example.com/apa-3.6.0-beta.1.dmg"/>
    </item>
    <item>
      <title>Version 0.2.0</title>
      <sparkle:shortVersionString>0.2.0</sparkle:shortVersionString>
      <link>https://github.com/aagedal/Aagedal-Photo-Agent-rs/releases/tag/v0.2.0</link>
    </item>
  </channel>
</rss>"#;

    const MAC_ARM: Platform = Platform { os: "macos", arch: "aarch64" };
    const MAC_INTEL: Platform = Platform { os: "macos", arch: "x86_64" };
    const WINDOWS: Platform = Platform { os: "windows", arch: "x86_64" };
    const WINDOWS_ARM: Platform = Platform { os: "windows", arch: "aarch64" };
    const LINUX: Platform = Platform { os: "linux", arch: "x86_64" };

    #[test]
    fn parses_sparkle_items_and_enclosures() {
        let items = parse_appcast(FIXTURE).unwrap();
        assert_eq!(items.len(), 3);
        let first = &items[0];
        assert_eq!(first.title, "Version 3.5");
        assert_eq!(first.version.as_deref(), Some("350"));
        assert_eq!(first.display_version(), Some("3.5.0"));
        assert_eq!(first.enclosures.len(), 4);
        assert_eq!(first.enclosures[0].arch, "aarch64");
        assert_eq!(first.enclosures[0].length, Some(123));
        assert_eq!(first.enclosures[3].arch, "universal");
        assert_eq!(items[1].channel.as_deref(), Some("beta"));
        assert_eq!(items[1].enclosures[0].os, "macos", "missing sparkle:os means macOS");
        assert_eq!(
            items[2].release_page(),
            Some("https://github.com/aagedal/Aagedal-Photo-Agent-rs/releases/tag/v0.2.0")
        );
    }

    #[test]
    fn the_sample_appcast_parses() {
        let xml = include_str!("../appcast.xml");
        let items = parse_appcast(xml).unwrap();
        assert!(!items.is_empty());
        // The sample lists this version, so a build from this tree is up to date.
        assert_eq!(
            evaluate(&items, current_version(), Platform::current(), None, true),
            CheckOutcome::UpToDate
        );
    }

    #[test]
    fn rejects_non_appcasts() {
        assert!(parse_appcast("<html><body/></html>").is_err());
        assert!(parse_appcast("not xml <").is_err());
    }

    #[test]
    fn versions_compare_like_sparkle() {
        use Ordering::*;
        assert_eq!(compare_versions("3.10", "3.9"), Greater);
        assert_eq!(compare_versions("3.5", "3.5.0"), Equal);
        assert_eq!(compare_versions("v3.5.1", "3.5"), Greater);
        assert_eq!(compare_versions("3.5.0-beta.2", "3.5.0"), Less);
        assert_eq!(compare_versions("3.5.0-beta.10", "3.5.0-beta.2"), Greater);
        assert_eq!(compare_versions("3.5.0-rc.1", "3.5.0-beta.9"), Greater);
        assert_eq!(compare_versions("3.5b1", "3.5"), Less);
        assert_eq!(compare_versions("0.2.0", "3.5.0"), Less);
        assert!(is_prerelease("3.6.0-beta.1"));
        assert!(!is_prerelease("3.6.0"));
    }

    #[test]
    fn picks_the_download_for_each_platform() {
        let items = parse_appcast(FIXTURE).unwrap();
        let url = |p| match evaluate(&items, "0.2.0", p, None, true) {
            CheckOutcome::Available(u) => (u.download_url, u.is_direct_download),
            other => panic!("{other:?}"),
        };
        assert_eq!(url(MAC_ARM).0, "https://example.com/apa-3.5.0-mac-arm64.dmg");
        assert_eq!(url(MAC_INTEL).0, "https://example.com/apa-3.5.0-mac-x86_64.dmg");
        assert_eq!(url(WINDOWS).0, "https://example.com/apa-3.5.0-windows.msi");
        assert_eq!(url(LINUX).0, "https://example.com/apa-3.5.0-linux.tar.gz");
        // No Windows ARM build: the release page instead.
        assert_eq!(
            url(WINDOWS_ARM),
            (
                "https://github.com/aagedal/Aagedal-Photo-Agent-rs/releases/tag/v3.5.0".to_string(),
                false
            )
        );
    }

    #[test]
    fn offers_only_newer_stable_releases_to_stable_builds() {
        let items = parse_appcast(FIXTURE).unwrap();
        match evaluate(&items, "0.2.0", MAC_ARM, None, true) {
            CheckOutcome::Available(u) => {
                assert_eq!(u.version, "3.5.0");
                assert_eq!(u.title, "Version 3.5");
                assert_eq!(u.notes, "New\n\n• Faster & better\n• Fixes");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(evaluate(&items, "3.5.0", MAC_ARM, None, true), CheckOutcome::UpToDate);
        assert_eq!(evaluate(&items, "4.0", MAC_ARM, None, true), CheckOutcome::UpToDate);
    }

    #[test]
    fn prerelease_builds_see_the_beta_channel() {
        let items = parse_appcast(FIXTURE).unwrap();
        match evaluate(&items, "3.5.0-beta.3", MAC_ARM, None, true) {
            CheckOutcome::Available(u) => assert_eq!(u.version, "3.6.0-beta.1"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn skipped_versions_only_silence_automatic_checks() {
        let items = parse_appcast(FIXTURE).unwrap();
        assert_eq!(
            evaluate(&items, "0.2.0", MAC_ARM, Some("3.5.0"), false),
            CheckOutcome::Skipped("3.5.0".into())
        );
        assert!(matches!(
            evaluate(&items, "0.2.0", MAC_ARM, Some("3.5.0"), true),
            CheckOutcome::Available(_)
        ));
        // Skipping an older release doesn't hide a newer one.
        assert!(matches!(
            evaluate(&items, "0.2.0", MAC_ARM, Some("3.4.0"), false),
            CheckOutcome::Available(_)
        ));
    }

    #[test]
    fn automatic_checks_run_at_most_daily() {
        let on = UpdatePrefs { automatic_checks: true, interval_secs: 60 };
        let never = UpdateState::default();
        assert!(automatic_check_due(on, &never, 1_000_000));
        let recent = UpdateState { last_check: Some(1_000_000 - DAY + 10), ..Default::default() };
        assert!(!automatic_check_due(on, &recent, 1_000_000), "an hourly setting still waits a day");
        let old = UpdateState { last_check: Some(1_000_000 - DAY), ..Default::default() };
        assert!(automatic_check_due(on, &old, 1_000_000));
        let weekly = UpdatePrefs { automatic_checks: true, interval_secs: 7 * DAY };
        assert!(!automatic_check_due(weekly, &old, 1_000_000));
        let off = UpdatePrefs { automatic_checks: false, interval_secs: DAY };
        assert!(!automatic_check_due(off, &never, 1_000_000));
    }

    #[test]
    fn prefs_use_sparkles_keys_and_defaults() {
        let dir = tempfile_dir();
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        assert_eq!(
            UpdatePrefs::load(&defaults),
            UpdatePrefs { automatic_checks: true, interval_secs: DAY }
        );
        UpdatePrefs::set_automatic_checks(&defaults, false).unwrap();
        UpdatePrefs::set_interval(&defaults, 7 * DAY).unwrap();
        assert_eq!(defaults.bool(KEY_AUTOMATIC_CHECKS), Some(false));
        assert_eq!(defaults.float(KEY_CHECK_INTERVAL), Some((7 * DAY) as f64));
        assert_eq!(
            UpdatePrefs::load(&defaults),
            UpdatePrefs { automatic_checks: false, interval_secs: 7 * DAY }
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    fn tempfile_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apa-updater-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn html_notes_become_plain_text() {
        assert_eq!(html_to_text("<p>One</p><p>Two&nbsp;&lt;3</p>"), "One\n\nTwo <3");
        assert_eq!(html_to_text("plain"), "plain");
    }
}
