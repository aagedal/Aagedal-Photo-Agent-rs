//! User-interface localization, shared with the SwiftUI app.
//!
//! Keys are the English text, as in SwiftUI's `Localizable.xcstrings`. `l10n/swiftui.json`
//! is imported from that catalog (`scripts/l10n/import_swift_catalog.py`), so a Rust string
//! worded exactly like SwiftUI's is translated already. Rust-only strings go in the other
//! `l10n/*.json` files. `build.rs` merges them into one table per language.
//!
//! Use [`tr!`](crate::tr) for every user-visible literal:
//!
//! ```ignore
//! .child(tr!("Copy JSON"))                       // &'static str
//! .child(tr!("Exported %lld photos", count))     // String, Swift-style specifiers
//! .child(tr!("%1$@ is #%2$lld", name, number))   // positional, for reordering
//! ```
//!
//! [`tr()`] translates a runtime `&str` that is itself a key (an enum's English
//! display name, say). Data stays English: metadata written to photos, file names,
//! persisted values, MCP protocol text and AI prompts never go through here.
//!
//! The language is SwiftUI's: `AppleLanguages` in SwiftUI's preferences domain (written by
//! Settings › General › Language in either app), else the system's preferred languages.
//! It is fixed at launch, as in SwiftUI, so a change applies after a restart.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

/// A UI language the app ships in. English is the source language and the fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    English,
    Norwegian,
    German,
    French,
    Spanish,
    ChineseSimplified,
}

impl Language {
    pub const ALL: [Language; 6] = [
        Language::English,
        Language::Norwegian,
        Language::German,
        Language::French,
        Language::Spanish,
        Language::ChineseSimplified,
    ];

    /// The catalog / `AppleLanguages` code, as SwiftUI's `AppLanguage.rawValue`.
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::Norwegian => "nb",
            Language::German => "de",
            Language::French => "fr",
            Language::Spanish => "es",
            Language::ChineseSimplified => "zh-Hans",
        }
    }

    /// The language's name in its own language, as macOS and SwiftUI show it.
    pub fn native_name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::Norwegian => "Norsk (bokmål)",
            Language::German => "Deutsch",
            Language::French => "Français",
            Language::Spanish => "Español",
            Language::ChineseSimplified => "简体中文",
        }
    }

    /// Maps a BCP 47 / Apple language identifier (`nb-NO`, `zh-Hans-CN`, `de_DE.UTF-8`)
    /// to a shipped language, the way `Bundle.preferredLocalizations` would.
    pub fn from_identifier(identifier: &str) -> Option<Language> {
        let id = identifier
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .replace('_', "-")
            .to_ascii_lowercase();
        let mut parts = id.split('-');
        let primary = parts.next().unwrap_or("");
        let rest: Vec<&str> = parts.collect();
        match primary {
            "en" => Some(Language::English),
            "nb" | "no" | "nn" => Some(Language::Norwegian),
            "de" => Some(Language::German),
            "fr" => Some(Language::French),
            "es" => Some(Language::Spanish),
            "zh" => {
                let traditional = rest
                    .iter()
                    .any(|p| matches!(*p, "hant" | "tw" | "hk" | "mo"));
                (!traditional).then_some(Language::ChineseSimplified)
            }
            _ => None,
        }
    }

    fn table_json(self) -> Option<&'static str> {
        match self {
            Language::English => None,
            Language::Norwegian => Some(include_str!(concat!(env!("OUT_DIR"), "/l10n_nb.json"))),
            Language::German => Some(include_str!(concat!(env!("OUT_DIR"), "/l10n_de.json"))),
            Language::French => Some(include_str!(concat!(env!("OUT_DIR"), "/l10n_fr.json"))),
            Language::Spanish => Some(include_str!(concat!(env!("OUT_DIR"), "/l10n_es.json"))),
            Language::ChineseSimplified => {
                Some(include_str!(concat!(env!("OUT_DIR"), "/l10n_zh-Hans.json")))
            }
        }
    }
}

/// The Settings › General › Language choice: follow the system, or a fixed language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageChoice {
    System,
    Fixed(Language),
}

impl LanguageChoice {
    pub fn all() -> Vec<LanguageChoice> {
        std::iter::once(LanguageChoice::System)
            .chain(Language::ALL.into_iter().map(LanguageChoice::Fixed))
            .collect()
    }

    pub fn display_name(self) -> &'static str {
        match self {
            LanguageChoice::System => tr("System Default"),
            LanguageChoice::Fixed(language) => language.native_name(),
        }
    }
}

const APPLE_LANGUAGES_KEY: &str = "AppleLanguages";

/// The override saved in SwiftUI's preferences domain, as SwiftUI's `AppLanguage.current`
/// reads it: the first `AppleLanguages` entry that maps to a shipped language.
pub fn saved_choice() -> LanguageChoice {
    crate::swift_defaults::shared()
        .string_array(APPLE_LANGUAGES_KEY)
        .and_then(|langs| langs.first().and_then(|l| Language::from_identifier(l)))
        .map_or(LanguageChoice::System, LanguageChoice::Fixed)
}

/// Saves the choice where SwiftUI's language picker does, so both apps follow it.
/// It takes effect on the next launch.
pub fn save_choice(choice: LanguageChoice) -> anyhow::Result<()> {
    use crate::swift_defaults::DefaultsValue;
    let value = match choice {
        LanguageChoice::System => None,
        LanguageChoice::Fixed(language) => Some(DefaultsValue::Array(vec![
            DefaultsValue::String(language.code().to_string()),
        ])),
    };
    crate::swift_defaults::shared().set(APPLE_LANGUAGES_KEY, value)
}

/// The language a launch would resolve to now: `AAGEDAL_PHOTO_AGENT_LANGUAGE` (for
/// development), then the saved override, then the system's preferred languages.
pub fn resolve_language() -> Language {
    if let Some(language) = std::env::var("AAGEDAL_PHOTO_AGENT_LANGUAGE")
        .ok()
        .and_then(|v| Language::from_identifier(&v))
    {
        return language;
    }
    if let LanguageChoice::Fixed(language) = saved_choice() {
        return language;
    }
    sys_locale::get_locales()
        .find_map(|id| Language::from_identifier(&id))
        .unwrap_or(Language::English)
}

static ACTIVE: OnceLock<Language> = OnceLock::new();
static LAUNCH_CHOICE: OnceLock<LanguageChoice> = OnceLock::new();
static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Fixes the UI language for this process. Call once at launch, before any UI is built.
/// Without it (tests, the MCP helper) every string stays English.
pub fn init() {
    let _ = LAUNCH_CHOICE.set(saved_choice());
    let _ = ACTIVE.set(resolve_language());
}

/// The Settings › General › Language choice this process launched with, to tell whether a
/// new choice still needs a restart.
pub fn launch_choice() -> LanguageChoice {
    LAUNCH_CHOICE.get().copied().unwrap_or(LanguageChoice::System)
}

/// Starts a detached shell that waits for this process to exit and then opens the app
/// again (the `.app` bundle on macOS, else this executable), as SwiftUI's Restart Now does.
/// The caller then quits normally, so unsaved-work and running-job warnings still apply.
pub fn spawn_relaunch_after_exit() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let pid = std::process::id();
    #[cfg(target_os = "macos")]
    let bundle = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(std::path::Path::to_path_buf);
    #[cfg(not(target_os = "macos"))]
    let bundle: Option<std::path::PathBuf> = None;
    #[cfg(unix)]
    {
        let reopen = if bundle.is_some() { "/usr/bin/open \"$0\"" } else { "\"$0\" &" };
        let target = bundle.unwrap_or(exe);
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("while kill -0 {pid} 2>/dev/null; do sleep 0.2; done; {reopen}"))
            .arg(target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
    }
    #[cfg(windows)]
    {
        let _ = bundle;
        let script = format!(
            "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; Start-Process -FilePath '{}'",
            exe.display().to_string().replace('\'', "''")
        );
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .spawn()?;
    }
    Ok(())
}

/// Whether [`init`] ran (the app), as opposed to tests and the MCP helper.
pub fn is_initialized() -> bool {
    ACTIVE.get().is_some()
}

/// The language this process shows its UI in.
pub fn active_language() -> Language {
    ACTIVE.get().copied().unwrap_or(Language::English)
}

fn table() -> &'static HashMap<String, String> {
    TABLE.get_or_init(|| {
        active_language()
            .table_json()
            .and_then(|json| serde_json::from_str::<HashMap<String, String>>(json).ok())
            .unwrap_or_default()
    })
}

/// Translates `key` (the English text) into the active language, or returns it unchanged.
pub fn tr(key: &str) -> &str {
    if ACTIVE.get().is_none_or(|l| *l == Language::English) {
        return key;
    }
    table().get(key).map_or(key, String::as_str)
}

/// Translates `key` and fills its Swift-style specifiers (`%@`, `%lld`, `%d`, `%.1f`,
/// positional `%2$@`, `%%`) with `args` in order. Use through [`tr!`](crate::tr).
pub fn trf(key: &str, args: &[&dyn Display]) -> String {
    format_swift(tr(key), args)
}

/// Fills a Swift/printf-style format with `args`. Unknown or missing arguments render
/// as nothing, so a bad translation never panics.
pub fn format_swift(format: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(format.len() + 16);
    let mut next_index = 0usize;
    let mut rest = format;
    while let Some(pos) = rest.find('%') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        match parse_spec(after) {
            Some(spec) if spec.conversion == '%' => {
                out.push('%');
                rest = &after[spec.len..];
            }
            Some(spec) => {
                let index = spec.position.map(|p| p - 1).unwrap_or_else(|| {
                    let i = next_index;
                    next_index += 1;
                    i
                });
                if let Some(arg) = args.get(index) {
                    let text = match spec.precision {
                        Some(precision) => format!("{:.*}", precision, arg),
                        None => arg.to_string(),
                    };
                    // Numbers in a localized UI read as SwiftUI's `Text("\(n)")` shows them:
                    // grouped, with the language's decimal separator. Not before `init()`, so
                    // tests and the MCP helper keep plain numbers.
                    let numeric = !matches!(spec.conversion, '@' | 's' | 'S' | 'c' | 'C' | 'p');
                    match ACTIVE.get() {
                        Some(_) if numeric => out.push_str(
                            &crate::locale_format::localize_number_text_in(
                                &text,
                                crate::locale_format::Locale::current(),
                            )
                            .unwrap_or(text),
                        ),
                        _ => out.push_str(&text),
                    }
                }
                rest = &after[spec.len..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// One parsed specifier, without its leading `%`.
#[derive(Debug, PartialEq, Eq)]
pub struct FormatSpec {
    /// 1-based `%N$` position.
    pub position: Option<usize>,
    pub precision: Option<usize>,
    pub conversion: char,
    /// Bytes consumed after the `%`.
    pub len: usize,
}

/// Parses `[N$][flags][width][.precision][length]conversion`.
pub fn parse_spec(s: &str) -> Option<FormatSpec> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        (start != *i).then(|| s[start..*i].parse::<usize>().ok()).flatten()
    };
    if bytes.first() == Some(&b'%') {
        return Some(FormatSpec { position: None, precision: None, conversion: '%', len: 1 });
    }
    let mut position = None;
    let save = i;
    if let Some(n) = digits(&mut i) {
        if bytes.get(i) == Some(&b'$') {
            position = Some(n);
            i += 1;
        } else {
            i = save;
        }
    }
    while i < bytes.len() && matches!(bytes[i], b'-' | b'+' | b'#' | b'0') {
        i += 1;
    }
    let _width = digits(&mut i);
    let mut precision = None;
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        precision = Some(digits(&mut i).unwrap_or(0));
    }
    while i < bytes.len() && matches!(bytes[i], b'h' | b'l' | b'q' | b'L' | b'z' | b't' | b'j') {
        i += 1;
    }
    let conversion = *bytes.get(i)? as char;
    if !"@dDiuUxXoOfFeEgGcCsSaAp".contains(conversion) {
        return None;
    }
    Some(FormatSpec { position, precision, conversion, len: i + 1 })
}

/// The specifiers of a format as comparable strings (`"1$@"`, `"lld"`…), positions made
/// explicit, so a key and its translation can be checked for the same arguments.
#[cfg(test)]
pub fn specifier_signature(format: &str) -> Vec<String> {
    let mut sig = Vec::new();
    let mut next = 0usize;
    let mut rest = format;
    while let Some(pos) = rest.find('%') {
        let after = &rest[pos + 1..];
        match parse_spec(after) {
            Some(spec) if spec.conversion == '%' => rest = &after[1..],
            Some(spec) => {
                let index = spec.position.unwrap_or_else(|| {
                    next += 1;
                    next
                });
                let kind = match spec.conversion {
                    '@' | 's' | 'S' => "string",
                    'f' | 'F' | 'e' | 'E' | 'g' | 'G' | 'a' | 'A' => "float",
                    _ => "int",
                };
                sig.push(format!("{index}:{kind}"));
                rest = &after[spec.len..];
            }
            None => rest = after,
        }
    }
    sig.sort();
    sig
}

/// `tr!("Literal")` → `&'static str`; `tr!("Exported %lld photos", n)` → `String`.
#[macro_export]
macro_rules! tr {
    ($key:literal) => {
        $crate::l10n::tr($key)
    };
    ($key:literal, $($arg:expr),+ $(,)?) => {
        $crate::l10n::trf($key, &[$(&$arg as &dyn ::std::fmt::Display),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_swift_specifiers() {
        assert_eq!(format_swift("Exported %lld photos", &[&3]), "Exported 3 photos");
        assert_eq!(format_swift("%@ and %@", &[&"a", &"b"]), "a and b");
        assert_eq!(format_swift("%2$@ før %1$@", &[&"a", &"b"]), "b før a");
        assert_eq!(format_swift("%.1f%% done", &[&12.345]), "12.3% done");
        assert_eq!(format_swift("100% sure", &[]), "100% sure");
        assert_eq!(format_swift("#%lld%@%@", &[&7, &" ", &"Ola"]), "#7 Ola");
        assert_eq!(format_swift("missing %@", &[]), "missing ");
    }

    #[test]
    fn maps_language_identifiers() {
        assert_eq!(Language::from_identifier("nb-NO"), Some(Language::Norwegian));
        assert_eq!(Language::from_identifier("no"), Some(Language::Norwegian));
        assert_eq!(Language::from_identifier("zh-Hans-CN"), Some(Language::ChineseSimplified));
        assert_eq!(Language::from_identifier("zh_CN.UTF-8"), Some(Language::ChineseSimplified));
        assert_eq!(Language::from_identifier("zh-Hant-TW"), None);
        assert_eq!(Language::from_identifier("de_DE.UTF-8"), Some(Language::German));
        assert_eq!(Language::from_identifier("sv-SE"), None);
    }

    #[test]
    fn signatures_ignore_reordering() {
        assert_eq!(specifier_signature("%1$@ has %2$lld"), specifier_signature("%@ has %lld"));
        assert_eq!(specifier_signature("%2$lld av %1$@"), specifier_signature("%@ of %lld"));
        assert_ne!(specifier_signature("%lld %@"), specifier_signature("%@ %lld"));
    }

    fn tables() -> Vec<(Language, HashMap<String, String>)> {
        Language::ALL
            .into_iter()
            .filter_map(|l| {
                l.table_json()
                    .map(|json| (l, serde_json::from_str(json).expect("valid l10n table")))
            })
            .collect()
    }

    /// Rust catalogs: every row has all five languages and keeps the key's specifiers.
    /// SwiftUI's catalog is checked by SwiftUI's `LocalizationCatalogTests`.
    #[test]
    fn rust_catalogs_are_complete_and_keep_specifiers() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("l10n");
        let mut bad = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with(".json") || name == "swiftui.json" {
                continue;
            }
            let catalog: HashMap<String, HashMap<String, String>> =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
            for (key, row) in catalog {
                for language in Language::ALL.into_iter().skip(1) {
                    match row.get(language.code()).filter(|v| !v.is_empty()) {
                        None => bad.push(format!("{name}: {key:?} lacks {}", language.code())),
                        Some(value) if specifier_signature(&key) != specifier_signature(value) => {
                            bad.push(format!("{name}: {key:?} → {value:?} changes specifiers"))
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        bad.sort();
        assert!(bad.is_empty(), "catalog problems:\n{}", bad.join("\n"));
    }

    /// Every `tr!("…")` literal in `src/` must be translated into every language.
    #[test]
    fn every_tr_literal_is_translated() {
        let tables = tables();
        let mut missing = Vec::new();
        for key in source_keys() {
            let langs: Vec<&str> = tables
                .iter()
                .filter(|(_, t)| !t.contains_key(key.as_str()))
                .map(|(l, _)| l.code())
                .collect();
            if !langs.is_empty() && !is_untranslatable(&key) {
                missing.push(format!("{key:?} ({})", langs.join(", ")));
            }
        }
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "{} tr! keys lack translations (add them to a Rust catalog in l10n/, see \
             docs/localization.md):\n{}",
            missing.len(),
            missing.join("\n")
        );
    }

    /// Keys with no words to translate (symbols, bare specifiers) may skip the catalog.
    fn is_untranslatable(key: &str) -> bool {
        let mut stripped = key.to_string();
        for spec in ["%lld", "%@", "%d", "%%"] {
            stripped = stripped.replace(spec, "");
        }
        !stripped.chars().any(|c| c.is_alphabetic())
    }

    fn source_keys() -> Vec<String> {
        let re = regex::Regex::new(r#"\btr!\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        let mut keys = Vec::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text: String = std::fs::read_to_string(&path)
                        .unwrap()
                        .lines()
                        .filter(|line| !line.trim_start().starts_with("//"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    for cap in re.captures_iter(&text) {
                        keys.push(unescape_rust_literal(&cap[1]));
                    }
                }
            }
        }
        keys
    }

    /// Undoes Rust string-literal escapes, including `\` line continuations.
    pub(crate) fn unescape_rust_literal(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('0') => out.push('\0'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('\'') => out.push('\''),
                Some('u') => {
                    let hex: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                Some('\n') => {
                    while chars.peek().is_some_and(|c| c.is_whitespace()) {
                        chars.next();
                    }
                }
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        }
        out
    }

    #[test]
    fn unescapes_literals() {
        assert_eq!(unescape_rust_literal(r#"a \"b\"\n"#), "a \"b\"\n");
        assert_eq!(unescape_rust_literal("one \\\n        two"), "one two");
        assert_eq!(unescape_rust_literal(r"\u{2318}K"), "⌘K");
    }
}
