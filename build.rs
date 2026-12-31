//! Embeds `macos/Info.plist` into the macOS app binary so microphone and speech-recognition
//! permission prompts work when the binary runs outside an app bundle (`cargo run`), and
//! merges the translation catalogs in `l10n/` into one table per language (see
//! `src/l10n.rs`).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=macos/Info.plist");
    build_l10n_tables();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let plist = std::path::Path::new(&manifest_dir).join("macos/Info.plist");
    println!(
        "cargo:rustc-link-arg-bin=aagedal-photo-agent=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist.display()
    );
}

/// The UI languages besides English. Keep in sync with `l10n::Language`.
const L10N_LANGS: [&str; 5] = ["nb", "de", "fr", "es", "zh-Hans"];

/// Merges `l10n/swiftui.json` (SwiftUI's catalog) with the Rust-only catalogs
/// (`l10n/*.json`, which win on conflict) into `$OUT_DIR/l10n_<lang>.json`, each a flat
/// `{english: translation}` object, so the app parses only the active language.
fn build_l10n_tables() {
    use std::collections::BTreeMap;
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let dir = std::path::Path::new(&manifest_dir).join("l10n");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
                .collect()
        })
        .unwrap_or_default();
    // SwiftUI's catalog first; the Rust catalogs override it in name order.
    files.sort_by_key(|p| {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        (name != "swiftui.json", name)
    });
    let mut tables: Vec<BTreeMap<String, String>> = vec![BTreeMap::new(); L10N_LANGS.len()];
    for path in files {
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
        let catalog: BTreeMap<String, BTreeMap<String, String>> = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("parsing {}: {e}", path.display()));
        for (key, row) in catalog {
            for (i, lang) in L10N_LANGS.iter().enumerate() {
                if let Some(value) = row.get(*lang).filter(|v| !v.is_empty()) {
                    tables[i].insert(key.clone(), value.clone());
                }
            }
        }
    }
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    for (i, lang) in L10N_LANGS.iter().enumerate() {
        let json = serde_json::to_string(&tables[i]).expect("serialize l10n table");
        std::fs::write(out_dir.join(format!("l10n_{lang}.json")), json)
            .expect("write l10n table");
    }
}
