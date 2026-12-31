//! Per-store round trips over a copy of real SwiftUI data (see the parent module docs).

use super::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Files directly in `dir` whose name satisfies `keep`, sorted.
fn files_in(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(&keep))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

// ---------------------------------------------------------------------------------------------
// .face_data/face_data.json
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore]
fn real_data_face_data() {
    use crate::face_data_store as store;
    let Some(root) = copy_root() else { return };
    let mut report = Report::new("face_data.json");
    let (mut faces, mut groups, mut number_detections, mut lens) = (0, 0, 0, 0);
    for (id, folder) in photo_folders(&root) {
        let path = store::data_file_path(&folder);
        let Ok(original) = std::fs::read(&path) else { continue };
        let name = label(&id, Path::new(".face_data/face_data.json"));
        let Some(db) = store::decode(&original, &folder) else {
            report.decode_failed.push(name);
            continue;
        };
        let value: Value = serde_json::from_slice(&original).unwrap();
        faces += value["faces"].as_array().map_or(0, Vec::len);
        groups += value["groups"].as_array().map_or(0, Vec::len);
        number_detections += value
            .get("numberDetections")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        lens += usize::from(value.get("lensStates").is_some() || value.get("activeLens").is_some());
        let once = store::encode(&db, &folder).unwrap();
        report.record(&name, &original, &once);
        let twice = store::encode(&store::decode(&once, &folder).unwrap(), &folder).unwrap();
        if once != twice {
            report.problems.push(format!("{name}: second round trip changed the bytes"));
        }

        // The reserved load + save path on a clone, the way the app saves with no edits.
        let tmp = clone_photo_folder(&folder, "rd_faces");
        let tmp_path = store::data_file_path(tmp.path());
        let stamp = FileStamp::of(&tmp_path);
        let reservation =
            store::FaceDataReservation::acquire(tmp.path(), store::LOAD_RESERVATION_WAIT).unwrap();
        match store::load(&reservation) {
            store::LoadOutcome::Loaded(db) => {
                store::save(&db, &reservation).unwrap();
                match stamp.changed(&tmp_path) {
                    Some("content changed") => report
                        .problems
                        .push(format!("{name}: a save without edits changed the file")),
                    Some(other) => report.notes.push(format!("{name}: save without edits: {other}")),
                    None => {}
                }
            }
            other => report.problems.push(format!("{name}: reserved load gave {other:?}")),
        }
    }
    report.notes.push(format!(
        "{faces} faces, {groups} groups, {number_detections} number detections, {lens} files with lens state"
    ));
    report.finish();
}

// ---------------------------------------------------------------------------------------------
// .face_data/match_roster.json
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore]
fn real_data_match_roster() {
    let Some(root) = copy_root() else { return };
    let mut report = Report::new("match_roster.json");
    for (id, folder) in photo_folders(&root) {
        let path = crate::match_roster::file_path(&folder);
        let Ok(original) = std::fs::read(&path) else { continue };
        let name = label(&id, Path::new(".face_data/match_roster.json"));
        let Some(roster) = crate::match_roster::load(&folder) else {
            report.decode_failed.push(name);
            continue;
        };
        let rewritten = crate::swift_json::encode_pretty_sorted(&roster).unwrap();
        report.record(&name, &original, &rewritten);
    }
    report.finish();
}

// ---------------------------------------------------------------------------------------------
// .photo_metadata/<file>.meta.json (+ voice memo transcripts, variable provenance)
// ---------------------------------------------------------------------------------------------

/// The photo a `.meta.json` belongs to: `sourceFile`, else the file name minus `.meta.json`.
fn photo_for_sidecar(folder: &Path, sidecar: &Path, value: &Value) -> PathBuf {
    let from_name = sidecar
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".meta.json"))
        .unwrap_or_default()
        .to_string();
    let source = value["sourceFile"].as_str().unwrap_or_default();
    if !source.is_empty() && folder.join(source).exists() {
        folder.join(source)
    } else {
        folder.join(from_name)
    }
}

#[test]
#[ignore]
fn real_data_metadata_sidecars() {
    use crate::metadata_sidecar::{self as sidecar, MetadataSidecar};
    let Some(root) = copy_root() else { return };
    let mut report = Report::new(".photo_metadata/*.meta.json");
    let mut noop = Report::new(".meta.json no-op modify");
    let mut provenance = Report::new(".meta.json variableProvenance load+save");
    let mut voice = Report::new(".meta.json voiceMemoTranscript");
    let mut iptc = Report::new(".meta.json metadata record apply+to_record");
    let (mut pending, mut legacy_only_version, mut legacy_only_schema) = (0, 0, 0);
    for (id, folder) in photo_folders(&root) {
        let dir = folder.join(sidecar::DIRECTORY_NAME);
        let files = files_in(&dir, |n| n.ends_with(".meta.json"));
        if files.is_empty() {
            continue;
        }
        let tmp = clone_photo_folder(&folder, "rd_meta");
        for file in files {
            let rel = file.strip_prefix(&folder).unwrap().to_path_buf();
            let name = label(&id, &rel);
            let original = std::fs::read(&file).unwrap();
            let value: Value = match serde_json::from_slice(&original) {
                Ok(v) => v,
                Err(_) => {
                    report.decode_failed.push(format!("{name} (not JSON)"));
                    continue;
                }
            };
            let parsed: MetadataSidecar = match serde_json::from_value(value.clone()) {
                Ok(p) => p,
                Err(e) => {
                    report.decode_failed.push(format!("{name}: {e}"));
                    continue;
                }
            };
            pending += usize::from(parsed.pending_changes);
            legacy_only_version += usize::from(parsed.schema_version.is_none() && parsed.version.is_some());
            legacy_only_schema += usize::from(parsed.schema_version.is_some() && parsed.version.is_none());
            let rewritten = sidecar::to_swift_json(&serde_json::to_value(&parsed).unwrap());
            report.record(&name, &original, &rewritten);

            // A no-op modify through the store must leave the file alone.
            let photo = photo_for_sidecar(tmp.path(), &tmp.path().join(&rel), &value);
            let tmp_file = tmp.path().join(&rel);
            for kind in ["modify", "modify_extension"] {
                noop.checked += 1;
                let stamp = FileStamp::of(&tmp_file);
                let result = if kind == "modify" {
                    sidecar::modify(&photo, |_| ()).map(|_| ())
                } else {
                    sidecar::modify_extension(&photo, |_| ()).map(|_| ())
                };
                match result {
                    Ok(()) => match stamp.changed(&tmp_file) {
                        None => noop.byte_identical += 1,
                        Some(what) => noop.problems.push(format!(
                            "{name}: no-op {kind}: {what} ({})",
                            describe_rewrite(&original, &std::fs::read(&tmp_file).unwrap_or_default())
                        )),
                    },
                    Err(e) => noop.notes.push(format!("{name}: no-op {kind} refused: {e}")),
                }
                // Restore the original for the next check.
                if std::fs::read(&tmp_file).ok().as_deref() != Some(original.as_slice()) {
                    std::fs::write(&tmp_file, &original).unwrap();
                }
            }

            if value.get("variableProvenance").is_some() {
                provenance.checked += 1;
                match crate::variable_provenance::load_photo_provenance(&photo) {
                    Some(p) => {
                        crate::variable_provenance::save_photo_provenance(&photo, Some(&p));
                        let after = std::fs::read(&tmp_file).unwrap();
                        if after == original {
                            provenance.byte_identical += 1;
                        } else {
                            let a: Value = serde_json::from_slice(&original).unwrap();
                            let b: Value = serde_json::from_slice(&after).unwrap();
                            let diff = json_diff(&a, &b);
                            for d in diff.all() {
                                *provenance.diffs.entry(d).or_default() += 1;
                            }
                            if !diff.is_empty() {
                                provenance
                                    .problems
                                    .push(format!("{name}: provenance load+save changed the file"));
                            }
                        }
                    }
                    None => provenance.decode_failed.push(name.clone()),
                }
                std::fs::write(&tmp_file, &original).unwrap();
            }

            // The descriptive record read into this app's model and merged back unchanged
            // (what a write of a pending record does) must keep every key and value.
            if let Some(record) = value.get("metadata").filter(|m| m.is_object()) {
                iptc.checked += 1;
                let read = crate::iptc_json::apply(record, &crate::metadata::PhotoMetadata::default());
                let back = crate::iptc_json::to_record(&read, Some(record));
                let diff = json_diff(record, &back);
                if diff.is_empty() {
                    iptc.semantic_identical += 1;
                }
                for d in diff.all() {
                    *iptc.diffs.entry(d).or_default() += 1;
                }
                if !diff.missing.is_empty() || !diff.changed.is_empty() {
                    iptc.problems.push(format!("{name}: metadata record changed by apply+to_record"));
                }
            }

            if value.get("voiceMemoTranscript").is_some() {
                voice.checked += 1;
                if let Err(e) = crate::voice_memo_transcript::validate_record_json(&value["voiceMemoTranscript"]) {
                    voice.problems.push(format!("{name}: SwiftUI record fails Rust validation: {e}"));
                }
                match crate::voice_memo_transcript::load_record(&photo) {
                    Some(record) => {
                        let back = serde_json::to_value(&record).unwrap();
                        let diff = json_diff(&value["voiceMemoTranscript"], &back);
                        if diff.is_empty() {
                            voice.semantic_identical += 1;
                        }
                        for d in diff.all() {
                            *voice.diffs.entry(d).or_default() += 1;
                        }
                    }
                    None => voice.decode_failed.push(name.clone()),
                }
                match crate::voice_memo_transcript::migrate_legacy_transcript(&photo) {
                    Ok(false) => {}
                    other => voice.problems.push(format!("{name}: legacy migration ran: {other:?}")),
                }
                if std::fs::read(&tmp_file).unwrap() != original {
                    voice.problems.push(format!("{name}: transcript checks rewrote the sidecar"));
                    std::fs::write(&tmp_file, &original).unwrap();
                }
            }
        }
    }
    report.notes.push(format!(
        "{pending} with pendingChanges, {legacy_only_version} with only `version`, {legacy_only_schema} with only `schemaVersion`"
    ));
    report.print();
    noop.print();
    provenance.print();
    voice.print();
    iptc.print();
    assert!(report.decode_failed.is_empty() && report.problems.is_empty());
    assert!(iptc.problems.is_empty(), "metadata records changed by a no-op merge");
    assert!(noop.problems.is_empty(), "no-op sidecar writes rewrote files");
    assert!(provenance.problems.is_empty() && provenance.decode_failed.is_empty());
    assert!(voice.problems.is_empty() && voice.decode_failed.is_empty());
}

/// Which top-level keys differ between two JSON documents (for problem lines).
fn describe_rewrite(a: &[u8], b: &[u8]) -> String {
    match (serde_json::from_slice::<Value>(a), serde_json::from_slice::<Value>(b)) {
        (Ok(a), Ok(b)) => {
            let diff = json_diff(&a, &b);
            let all: Vec<String> = diff.all().collect();
            if all.is_empty() {
                "same JSON, different bytes".to_string()
            } else {
                all.join("; ")
            }
        }
        _ => "not JSON".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// .photo_metadata/mission_context.json and mission_plans.json
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore]
fn real_data_mission_context() {
    let Some(root) = copy_root() else { return };
    let mut report = Report::new("mission_context.json");
    for (id, folder) in photo_folders(&root) {
        let path = crate::planning::folder_mission_context_path(&folder);
        let Ok(original) = std::fs::read(&path) else { continue };
        let name = label(&id, path.strip_prefix(&folder).unwrap());
        let Some(ctx) = crate::mission_compat::load_context_file(&path) else {
            report.decode_failed.push(name);
            continue;
        };
        let tmp = TempDir::new("rd_ctx");
        let tmp_path = crate::planning::folder_mission_context_path(tmp.path());
        std::fs::create_dir_all(tmp_path.parent().unwrap()).unwrap();
        std::fs::write(&tmp_path, &original).unwrap();
        crate::mission_compat::save_context(&ctx, tmp.path()).unwrap();
        report.record(&name, &original, &std::fs::read(&tmp_path).unwrap());
    }
    report.finish();
}

#[test]
#[ignore]
fn real_data_mission_plans() {
    use crate::mission_compat::{MISSION_PLANS_FILE, MissionPlanFile};
    let Some(root) = copy_root() else { return };
    let mut report = Report::new("mission_plans.json");
    let src = root.join("secondary").join(MISSION_PLANS_FILE);
    let Ok(original) = std::fs::read(&src) else {
        report.notes.push("no mission_plans.json".into());
        report.finish();
        return;
    };
    let tmp = TempDir::new("rd_missions");
    let file = MissionPlanFile::new(tmp.join(MISSION_PLANS_FILE), tmp.join("state"), None);
    std::fs::write(tmp.join(MISSION_PLANS_FILE), &original).unwrap();
    let store = file.load();
    let value: Value = serde_json::from_slice(&original).unwrap();
    let missions = value["missions"].as_array().map_or(0, Vec::len);
    if store.missions.len() != missions {
        report.problems.push(format!("decoded {} of {missions} missions", store.missions.len()));
    }
    file.save(&store).unwrap();
    report.record(MISSION_PLANS_FILE, &original, &std::fs::read(tmp.join(MISSION_PLANS_FILE)).unwrap());
    report.notes.push(format!(
        "{} missions, {} quick presets",
        store.missions.len(),
        store.quick_presets.len()
    ));
    report.finish();
}

// ---------------------------------------------------------------------------------------------
// Teams/teams/*.json (+ tombstones), local and iCloud copies
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore]
fn real_data_teams() {
    use crate::team_storage as ts;
    let Some(root) = copy_root() else { return };
    let mut report = Report::new("Teams/teams/*.json");
    for (lib, lib_root) in [
        ("app-support", root.join("app-support").join("Teams")),
        ("icloud", root.join("icloud").join("Teams")),
    ] {
        let dir = ts::teams_dir(&lib_root);
        let files = files_in(&dir, |n| n.ends_with(".json"));
        let tombstones = files_in(&dir, |n| n.ends_with(".deleted"));
        for file in &files {
            let name = format!("{lib}/{}", file.file_name().unwrap().to_string_lossy());
            let original = std::fs::read(file).unwrap();
            match serde_json::from_slice::<crate::teams::Team>(&original) {
                Ok(team) => {
                    report.record(&name, &original, &ts::encode_team(&team).unwrap());
                }
                Err(e) => report.decode_failed.push(format!("{name}: {e}")),
            }
        }
        // Load + save with no edits through the library, on a copy: nothing may change except
        // what SwiftUI's own load does (expired tombstones and shadowed records are purged).
        let tmp = TempDir::new("rd_teams");
        copy_tree(&lib_root, tmp.path());
        let before = snapshot(tmp.path());
        let store = ts::load_team_store_with_legacy(tmp.path(), None);
        let after_load = snapshot(tmp.path());
        let (c, ch, r) = snapshot_diff(&before, &after_load);
        if !c.is_empty() || !ch.is_empty() || !r.is_empty() {
            report.notes.push(format!("{lib}: load created {c:?} changed {ch:?} removed {r:?}"));
        }
        ts::save_team_store_to(tmp.path(), &store).unwrap();
        let (c, ch, r) = snapshot_diff(&after_load, &snapshot(tmp.path()));
        if !c.is_empty() || !ch.is_empty() || !r.is_empty() {
            report
                .problems
                .push(format!("{lib}: save without edits created {c:?} changed {ch:?} removed {r:?}"));
        }
        report.notes.push(format!(
            "{lib}: {} team files, {} tombstones, {} teams loaded",
            files.len(),
            tombstones.len(),
            store.teams.len()
        ));
    }
    report.finish();
}

// ---------------------------------------------------------------------------------------------
// Lists: structured/{personShown.txt, keywords.txt, library.json}, approved/*
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore]
fn real_data_lists() {
    use crate::swift_lists as sl;
    let Some(root) = copy_root() else { return };
    let mut report = Report::new("Lists");
    for (lib, lists) in [
        ("app-support", root.join("app-support").join("Lists")),
        ("icloud", root.join("icloud").join("Lists")),
    ] {
        for rel in [sl::PERSON_SHOWN_REL_PATH, sl::KEYWORDS_REL_PATH] {
            let Ok(bytes) = std::fs::read(lists.join(rel)) else { continue };
            report.checked += 1;
            let text = match sl::decode_managed_text(&bytes) {
                Ok(t) => t.to_string(),
                Err(e) => {
                    report.decode_failed.push(format!("{lib}/{rel}: {e}"));
                    continue;
                }
            };
            let nodes = sl::parse_swift_structured_text(&text);
            let back = sl::serialize_swift_structured(&nodes);
            if back.as_bytes() == bytes.as_slice() {
                report.byte_identical += 1;
                report.semantic_identical += 1;
            } else {
                // Same tree after a second parse means only formatting was normalized.
                let same_tree = sl::parse_swift_structured_text(&back) == nodes;
                report.notes.push(format!(
                    "{lib}/{rel}: re-serialized text differs ({} -> {} lines, same tree: {same_tree})",
                    text.lines().count(),
                    back.lines().count()
                ));
                if same_tree {
                    report.semantic_identical += 1;
                } else {
                    report.problems.push(format!("{lib}/{rel}: tree changed on re-serialize"));
                }
            }
        }
        if let Ok(bytes) = std::fs::read(lists.join(sl::LIBRARY_REL_PATH)) {
            let name = format!("{lib}/{}", sl::LIBRARY_REL_PATH);
            match sl::LibraryDocument::decode(&bytes) {
                Ok(doc) => {
                    report.record(&name, &bytes, &doc.encode());
                    // The app-level mapping (lists in, lists out) must give the same files.
                    let keywords = std::fs::read(lists.join(sl::KEYWORDS_REL_PATH))
                        .ok()
                        .and_then(|b| sl::decode_managed_text(&b).ok().map(str::to_string))
                        .unwrap_or_default();
                    let mut rust_lists = sl::keyword_lists_from_swift(&keywords, &doc);
                    sl::normalize_keyword_lists_for_swift(&mut rust_lists);
                    let (kw_back, doc_back) = sl::keyword_lists_to_swift(&rust_lists, &doc);
                    report.record(&format!("{name} (via Rust lists)"), &bytes, &doc_back.encode());
                    let kw_nodes = sl::parse_swift_structured_text(&keywords);
                    if sl::parse_swift_structured_text(&kw_back) != kw_nodes {
                        report.problems.push(format!("{lib}: keywords.txt tree changed via Rust lists"));
                    }
                }
                Err(e) => report.decode_failed.push(format!("{name}: {e}")),
            }
        }
        for file in files_in(&lists.join("approved"), |n| n.ends_with(".txt")) {
            let name = format!("{lib}/approved/{}", file.file_name().unwrap().to_string_lossy());
            let bytes = std::fs::read(&file).unwrap();
            report.checked += 1;
            let text = String::from_utf8_lossy(&bytes);
            let entries = sl::parse_approved_list(&text);
            let back = sl::encode_approved_list(&entries);
            if back.as_bytes() == bytes.as_slice() {
                report.byte_identical += 1;
                report.semantic_identical += 1;
            } else if sl::parse_approved_list(&back) == entries {
                report.semantic_identical += 1;
                report.notes.push(format!("{name}: re-encoded text differs, same {} entries", entries.len()));
            } else {
                report.problems.push(format!("{name}: entries changed on re-encode"));
            }
        }
    }
    report.finish();
}

// ---------------------------------------------------------------------------------------------
// Watermarks/items/*/meta.json, DeadlineProfiles/profiles.json (Rust reads only)
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore]
fn real_data_watermarks() {
    let Some(root) = copy_root() else { return };
    let mut report = Report::new("Watermarks/items/*/meta.json");
    for (lib, items) in [
        ("app-support", root.join("app-support").join("Watermarks").join("items")),
        ("icloud", root.join("icloud").join("Watermarks").join("items")),
    ] {
        let dirs: Vec<PathBuf> = std::fs::read_dir(&items)
            .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
            .unwrap_or_default();
        let assets = crate::swift_watermarks::list_assets(&items);
        report.checked += dirs.len();
        report.semantic_identical += assets.len();
        if assets.len() != dirs.len() {
            report.problems.push(format!("{lib}: decoded {} of {} watermark items", assets.len(), dirs.len()));
        }
        for dir in &dirs {
            if !dir.join("image.png").exists() {
                report.notes.push(format!("{lib}: an item has no image.png"));
            }
        }
    }
    report.finish();
}

#[test]
#[ignore]
fn real_data_deadline_profiles() {
    let Some(root) = copy_root() else { return };
    let mut report = Report::new("DeadlineProfiles/profiles.json");
    let path = root.join("app-support").join("DeadlineProfiles").join("profiles.json");
    if let Ok(bytes) = std::fs::read(&path) {
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        let count = value["profiles"].as_array().map_or(0, Vec::len);
        report.checked = 1;
        let doc = crate::atomic_json_store::AtomicJsonStore::new(&path, 2).load();
        match doc {
            Ok(crate::atomic_json_store::AtomicLoad::Document { .. }) => report.semantic_identical = 1,
            other => report.problems.push(format!("atomic store load: {:?}", other.map(|_| ()))),
        }
        report.notes.push(format!("{count} profiles in the file"));
    }
    report.finish();
}

// ---------------------------------------------------------------------------------------------
// <import root>/.aagedal_import_ledger.jsonl
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore]
fn real_data_import_ledger() {
    use crate::import_ledger as ledger;
    let Some(root) = copy_root() else { return };
    let mut report = Report::new(".aagedal_import_ledger.jsonl");
    let import_root = root.join("import-root");
    let Ok(text) = std::fs::read_to_string(import_root.join(ledger::LEDGER_FILE)) else {
        report.notes.push("no ledger".into());
        report.finish();
        return;
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    // The line Rust would append for each decoded entry must match SwiftUI's line exactly.
    let tmp = TempDir::new("rd_ledger");
    for (i, line) in lines.iter().enumerate() {
        let name = format!("line {}", i + 1);
        match serde_json::from_str::<ledger::LedgerEntry>(line) {
            Ok(entry) => {
                let _ = std::fs::remove_file(ledger::ledger_path(tmp.path()));
                ledger::append(tmp.path(), &[entry]).unwrap();
                let written = std::fs::read_to_string(ledger::ledger_path(tmp.path())).unwrap();
                report.record(&name, line.as_bytes(), written.trim_end_matches('\n').as_bytes());
            }
            Err(e) => report.decode_failed.push(format!("{name}: {e}")),
        }
    }
    let loaded = ledger::load(&import_root);
    if loaded.len() != lines.len() {
        report.problems.push(format!("load() returned {} of {} lines", loaded.len(), lines.len()));
    }
    report.finish();
}

// ---------------------------------------------------------------------------------------------
// XMP sidecars: develop, masks, aaphoto: watermark, anonymizer and layer order
// ---------------------------------------------------------------------------------------------

/// Properties a save may legitimately change.
fn expected_xmp_change(path: &str) -> bool {
    path.starts_with("/xmp:MetadataDate")
        || path.starts_with("/xmp:ModifyDate")
        || path.starts_with("/xmpMM:")
}

/// Tallies XMP differences by generic path.
#[derive(Default)]
struct XmpTally {
    files: usize,
    byte_identical: usize,
    clean: usize,
    missing: BTreeMap<String, usize>,
    added: BTreeMap<String, usize>,
    changed: BTreeMap<String, usize>,
    examples: BTreeMap<String, String>,
}

impl XmpTally {
    fn add(&mut self, file: &str, before: &BTreeMap<String, String>, after: &BTreeMap<String, String>, ignore: &dyn Fn(&str) -> bool) {
        self.files += 1;
        let (m, a, c) = xmp_diff(before, after);
        let keep = |p: &String| !expected_xmp_change(p) && !ignore(p);
        let (m, a, c): (Vec<_>, Vec<_>, Vec<_>) = (
            m.into_iter().filter(keep).collect(),
            a.into_iter().filter(keep).collect(),
            c.into_iter().filter(keep).collect(),
        );
        if m.is_empty() && a.is_empty() && c.is_empty() {
            self.clean += 1;
        }
        for (kind, map, list) in [
            ("missing", &mut self.missing, m),
            ("added", &mut self.added, a),
            ("changed", &mut self.changed, c),
        ] {
            let mut seen = BTreeSet::new();
            for p in list {
                let g = generic_xmp_path(p.split(' ').next().unwrap_or(&p));
                if seen.insert(g.clone()) {
                    *map.entry(g.clone()).or_default() += 1;
                    self.examples.entry(format!("{kind} {g}")).or_insert_with(|| format!("{file}: {p}"));
                }
            }
        }
    }

    fn print(&self, title: &str) {
        eprintln!(
            "REPORT {title}: files={} byte_identical={} semantically_clean={}",
            self.files, self.byte_identical, self.clean
        );
        for (kind, map) in [("missing", &self.missing), ("added", &self.added), ("changed", &self.changed)] {
            for (path, n) in map {
                eprintln!("  {kind} x{n}: {path}   e.g. {}", self.examples[&format!("{kind} {path}")]);
            }
        }
    }
}

/// `(photo, sidecar)` pairs in a folder: each `<stem>.xmp` with the photo it belongs to (the
/// RAW when a RAW and a JPEG share the stem). `<name>.<ext>.xmp` sidecars are skipped.
fn xmp_pairs(folder: &Path) -> Vec<(PathBuf, PathBuf)> {
    let files = files_in(folder, |_| true);
    let mut out = Vec::new();
    for xmp in files.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"))) {
        let stem = xmp.file_stem().unwrap().to_string_lossy().into_owned();
        if folder.join(&stem).is_file() {
            continue; // `IMG.ARW.xmp` (darktable)
        }
        let candidates: Vec<&PathBuf> = files
            .iter()
            .filter(|p| p.file_stem().is_some_and(|s| s.to_string_lossy() == stem) && *p != xmp)
            .collect();
        let photo = candidates
            .iter()
            .find(|p| crate::decoder::is_raw_path(p))
            .or_else(|| candidates.first())
            .map(|p| (*p).clone());
        if let Some(photo) = photo {
            out.push((photo, xmp.clone()));
        }
    }
    out
}

#[test]
#[ignore]
fn real_data_xmp_sidecars() {
    let Some(root) = copy_root() else { return };
    let mut noop = XmpTally::default();
    let mut edit = XmpTally::default();
    let mut features: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut model: BTreeMap<String, usize> = BTreeMap::new();
    let mut model_examples: BTreeMap<String, String> = BTreeMap::new();
    let only = std::env::var("APA_REAL_DATA_ONLY_FOLDER").ok();
    for (id, folder) in photo_folders(&root) {
        if only.as_deref().is_some_and(|o| o != id) {
            continue;
        }
        let pairs = xmp_pairs(&folder);
        if pairs.is_empty() {
            continue;
        }
        let tmp = clone_photo_folder(&folder, "rd_xmp");
        for (photo, xmp) in pairs {
            let photo = tmp.path().join(photo.file_name().unwrap());
            let xmp = tmp.path().join(xmp.file_name().unwrap());
            let name = label(&id, Path::new(xmp.file_name().unwrap()));
            let original = std::fs::read_to_string(&xmp).unwrap_or_default();
            let before = flatten_xmp(&original);
            for (feature, needle) in [
                ("masks", "/crs:MaskGroupBasedCorrections"),
                ("watermarks", "/aaphoto:WatermarkLayers"),
                ("layer order", "/aaphoto:LayerOrder"),
                ("anonymizer", "aaphoto:Anonymizer"),
                ("ai masks", "aaphoto:AIMask"),
                ("tone curve", "/crs:ToneCurvePV2012"),
                ("apa", "/apa:"),
            ] {
                if before.keys().any(|k| k.contains(needle)) {
                    *features.entry(feature).or_default() += 1;
                }
            }
            let bundle = crate::metadata::read_metadata(&photo);

            // 1. Save what was read, unchanged.
            if let Err(e) = crate::metadata::write_metadata(&photo, &bundle.metadata, bundle.edits.as_ref()) {
                failures.push(format!("{name}: no-op save failed: {e:#}"));
                continue;
            }
            let after = std::fs::read_to_string(&xmp).unwrap_or_default();
            if after == original {
                noop.byte_identical += 1;
            }
            noop.add(&name, &before, &flatten_xmp(&after), &|_| false);
            // What either app reads back must be what was read before the save.
            let reread = crate::metadata::read_metadata(&photo);
            let diff = json_diff(
                &serde_json::to_value(&bundle.metadata).unwrap(),
                &serde_json::to_value(&reread.metadata).unwrap(),
            );
            for d in diff.all() {
                *model.entry(format!("metadata {d}")).or_default() += 1;
                model_examples.entry(format!("metadata {d}")).or_insert_with(|| name.clone());
            }
            let edits_diff = json_diff(
                &serde_json::to_value(&bundle.edits).unwrap(),
                &serde_json::to_value(&reread.edits).unwrap(),
            );
            for d in edits_diff.all() {
                *model.entry(format!("edits {d}")).or_default() += 1;
                model_examples.entry(format!("edits {d}")).or_insert_with(|| name.clone());
            }

            // 2. A descriptive edit: only the headline may change.
            let mut meta = bundle.metadata.clone();
            meta.headline = format!("{} [round trip]", meta.headline);
            if let Err(e) = crate::metadata::write_metadata(&photo, &meta, bundle.edits.as_ref()) {
                failures.push(format!("{name}: headline save failed: {e:#}"));
                continue;
            }
            let after = std::fs::read_to_string(&xmp).unwrap_or_default();
            edit.add(&name, &before, &flatten_xmp(&after), &|p| p.starts_with("/photoshop:Headline"));
        }
    }
    eprintln!("XMP features in the originals: {features:?}");
    noop.print("XMP no-op save (read, then write what was read)");
    eprintln!("REPORT XMP no-op save, model re-read: {} distinct differences", model.len());
    for (d, n) in &model {
        eprintln!("  x{n}: {d}   e.g. {}", model_examples[d]);
    }
    edit.print("XMP headline edit");
    for f in &failures {
        eprintln!("  FAILED {f}");
    }
}

// ---------------------------------------------------------------------------------------------
// .photo_versions/catalogs/*.versions.json
// ---------------------------------------------------------------------------------------------

fn sha256_hex(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).unwrap_or_default();
    Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Photos in `folder` that own a folder-local catalog, with the catalog path.
fn catalog_photos(folder: &Path) -> Vec<(PathBuf, PathBuf)> {
    let catalogs = folder.join(".photo_versions").join("catalogs");
    let docs = files_in(&catalogs, |n| n.ends_with(".versions.json"));
    let sizes: BTreeSet<u64> = docs
        .iter()
        .filter_map(|p| serde_json::from_slice::<Value>(&std::fs::read(p).ok()?).ok())
        .filter_map(|v| v["source"]["byteCount"].as_u64())
        .collect();
    let mut out = Vec::new();
    for photo in files_in(folder, |_| true) {
        if !crate::decoder::is_supported_photo(&photo) {
            continue;
        }
        let Ok(len) = std::fs::metadata(&photo).map(|m| m.len()) else { continue };
        if !sizes.contains(&len) {
            continue;
        }
        let doc = catalogs.join(format!("{}.versions.json", sha256_hex(&photo)));
        if doc.is_file() {
            out.push((photo, doc));
        }
    }
    out
}

#[test]
#[ignore]
fn real_data_version_catalogs() {
    use crate::edits::EditSettings;
    let Some(root) = copy_root() else { return };
    let mut noop = Report::new(".photo_versions no-op sync");
    let mut rename = Report::new(".photo_versions rename a version");
    let mut settings = Report::new(".photo_versions change a version's settings");
    for (id, folder) in photo_folders(&root) {
        if !folder.join(".photo_versions").is_dir() {
            continue;
        }
        let tmp = clone_photo_folder(&folder, "rd_versions");
        for (photo, doc) in catalog_photos(tmp.path()) {
            let name = label(&id, Path::new(".photo_versions/catalogs/<sha>.versions.json"));
            let original = std::fs::read(&doc).unwrap();
            let original_value: Value = serde_json::from_slice(&original).unwrap();
            let count = original_value["versions"].as_array().map_or(0, Vec::len);
            let versions_dir = tmp.path().join(".photo_versions");

            // Read, then sync what was read: the catalog and its folder must stay untouched.
            let before = snapshot(&versions_dir);
            let stamp = FileStamp::of(&doc);
            let bundle = crate::metadata::read_metadata(&photo);
            let Some(edits) = bundle.edits.clone() else {
                noop.problems.push(format!("{name}: read gave no develop settings for {count} versions"));
                continue;
            };
            noop.checked += 1;
            if edits.versions.len() != count {
                noop.problems.push(format!("{name}: read {} of {count} versions", edits.versions.len()));
            }
            crate::photo_versions::sync(&photo, &edits, || None);
            match stamp.changed(&doc) {
                None => {
                    noop.byte_identical += 1;
                    noop.semantic_identical += 1;
                }
                Some(how) => noop.problems.push(format!("{name}: sync without edits: {how}")),
            }
            let (created, changed, removed) = snapshot_diff(&before, &snapshot(&versions_dir));
            if !(created.is_empty() && changed.is_empty() && removed.is_empty()) {
                noop.problems.push(format!(
                    "{name}: sync without edits created {created:?}, changed {changed:?}, removed {removed:?}"
                ));
            }
            if count == 0 {
                continue;
            }

            // Rename the first version: only its name and the update dates may change.
            let mut renamed = edits.clone();
            renamed.versions[0].name = format!("{} (renamed)", renamed.versions[0].name);
            crate::photo_versions::sync(&photo, &renamed, || None);
            let after: Value = serde_json::from_slice(&std::fs::read(&doc).unwrap()).unwrap();
            rename.checked += 1;
            let diff = json_diff(&original_value, &after);
            let unexpected: Vec<String> = diff
                .all()
                .into_iter()
                .filter(|d| !d.contains(".name") && !d.contains("updatedAt"))
                .collect();
            if after["versions"][0]["name"].as_str().is_none_or(|n| !n.ends_with(" (renamed)")) {
                rename.problems.push(format!("{name}: the new name was not stored"));
            } else if unexpected.is_empty() {
                rename.semantic_identical += 1;
            } else {
                rename.problems.push(format!("{name}: a rename also changed {unexpected:?}"));
            }
            for (i, v) in original_value["versions"].as_array().unwrap().iter().enumerate().skip(1) {
                if after["versions"][i] != *v {
                    rename.problems.push(format!("{name}: an untouched version changed"));
                }
            }

            // Change the first version's exposure: its snapshot changes, nothing else does.
            let reread = crate::metadata::read_metadata(&photo).edits.unwrap();
            let mut changed = reread.clone();
            let mut s: EditSettings = serde_json::from_str(&changed.versions[0].settings_json).unwrap();
            s.exposure += 0.5;
            changed.versions[0].settings_json = serde_json::to_string(&s).unwrap();
            let before_settings: Value = serde_json::from_slice(&std::fs::read(&doc).unwrap()).unwrap();
            crate::photo_versions::sync(&photo, &changed, || None);
            let after: Value = serde_json::from_slice(&std::fs::read(&doc).unwrap()).unwrap();
            settings.checked += 1;
            let diff = json_diff(&before_settings, &after);
            let mut paths: Vec<String> = diff.all().collect();
            paths.sort();
            paths.dedup();
            let touched_exposure = paths.iter().any(|p| p.contains("exposure2012"));
            let outside: Vec<&String> = paths
                .iter()
                .filter(|p| !p.contains("snapshot") && !p.contains("updatedAt"))
                .collect();
            let dropped: Vec<&String> = diff.missing.iter().collect();
            if !touched_exposure {
                settings.problems.push(format!("{name}: exposure was not stored"));
            } else if !outside.is_empty() || !dropped.is_empty() {
                settings.problems.push(format!(
                    "{name}: a settings change also changed {outside:?}, dropped {dropped:?}"
                ));
            } else {
                settings.semantic_identical += 1;
            }
            settings.notes.push(format!("{name}: settings change touched {paths:?}"));
            let extras = versions_dir.join("rust");
            settings.notes.push(format!(
                "{name}: companion files after the change: {}",
                files_in(&extras, |_| true).len()
            ));
        }
    }
    noop.finish();
    rename.finish();
    settings.finish();
}

// ---------------------------------------------------------------------------------------------
// Templates/*.json and Templates/Develop/*.json
// ---------------------------------------------------------------------------------------------

fn check_template_dir<K: crate::swift_templates::TemplateKind>(
    report: &mut Report,
    lib: &str,
    dir: &Path,
    legacy: Option<&Path>,
    rename: impl Fn(&mut K::Item),
) {
    use crate::swift_codable::{SwiftJsonFormat, to_swift_json};
    use crate::swift_templates::Library;
    let files = files_in(dir, |n| n.ends_with(".json") && !n.starts_with('.'));
    for path in &files {
        let name = format!("{lib}/<id>.json");
        let bytes = std::fs::read(path).unwrap();
        let Some(doc) = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v.as_object().cloned())
        else {
            report.decode_failed.push(format!("{name}: not a JSON object"));
            continue;
        };
        let Some(item) = K::decode(&doc) else {
            report.decode_failed.push(format!("{name}: SwiftUI's model would read it, Rust skips it"));
            continue;
        };
        let back = to_swift_json(&Value::Object(K::encode(&item, Some(&doc))), SwiftJsonFormat::COMPACT_SORTED);
        report.record(&name, &bytes, back.as_bytes());
    }
    if files.is_empty() {
        return;
    }

    // Load and save a copy without edits: nothing in the library may change.
    let tmp = TempDir::new("rd_templates");
    let lib_dir = tmp.join("lib");
    let state = tmp.join("state");
    std::fs::create_dir_all(&lib_dir).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    for path in &files {
        clone_file(path, &lib_dir.join(path.file_name().unwrap()));
    }
    for marker in files_in(dir, |n| n.ends_with(".deleted")) {
        clone_file(&marker, &lib_dir.join(marker.file_name().unwrap()));
    }
    let library = Library::<K>::new(lib_dir.clone(), state.clone(), state.join("no-legacy.json"), true);
    let before = snapshot(&lib_dir);
    let items = library.load();
    library.save(&items).unwrap();
    let (created, changed, removed) = snapshot_diff(&before, &snapshot(&lib_dir));
    if !(created.is_empty() && changed.is_empty() && removed.is_empty()) {
        report.problems.push(format!(
            "{lib}: save without edits created {created:?}, changed {changed:?}, removed {removed:?}"
        ));
    }

    // Rename the first template: one file changes, and only its name.
    let mut edited = items.clone();
    rename(&mut edited[0]);
    let id = K::id(&edited[0]).to_string();
    let file = lib_dir.join(format!("{id}.json"));
    let original: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    library.save(&edited).unwrap();
    let (created, changed, removed) = snapshot_diff(&before, &snapshot(&lib_dir));
    if !created.is_empty() || !removed.is_empty() || changed.len() != 1 {
        report.problems.push(format!(
            "{lib}: a rename created {created:?}, changed {changed:?}, removed {removed:?}"
        ));
    }
    let after: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let diff: Vec<String> = json_diff(&original, &after).all().collect();
    report.notes.push(format!("{lib}: rename changed {diff:?}"));
    // SwiftUI's own encoder always writes `schemaVersion` (and `includesCrop` for Develop
    // templates), so a rewrite adds them to files saved before they existed.
    let allowed = |d: &String| {
        d.contains("$.name") || d == "added $.schemaVersion (number)" || d == "added $.schemaVersion (1)"
            || d.starts_with("added $.includesCrop")
    };
    if !diff.iter().all(allowed) {
        report.problems.push(format!("{lib}: a rename changed more than the name"));
    }

    // The one-time import of the legacy Rust file (a copy), run twice.
    let Some(legacy) = legacy.filter(|p| p.is_file()) else { return };
    let tmp = TempDir::new("rd_templates_legacy");
    let lib_dir = tmp.join("lib");
    let state = tmp.join("state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&lib_dir).unwrap();
    for path in &files {
        clone_file(path, &lib_dir.join(path.file_name().unwrap()));
    }
    let legacy_copy = state.join(legacy.file_name().unwrap());
    clone_file(legacy, &legacy_copy);
    let originals = snapshot(&lib_dir);
    let library = Library::<K>::new(lib_dir.clone(), state.clone(), legacy_copy.clone(), true);
    let first = library.load();
    let after_first = snapshot(&lib_dir);
    let (created, changed, removed) = snapshot_diff(&originals, &after_first);
    report.notes.push(format!(
        "{lib}: legacy import added {} files ({} templates now), changed {}, removed {}; legacy file kept as backup: {}",
        created.len(),
        first.len(),
        changed.len(),
        removed.len(),
        files_in(&state, |n| n.contains(".json") && n != "compat_migrations.json")
            .iter()
            .any(|p| p != &legacy_copy)
    ));
    if !changed.is_empty() || !removed.is_empty() {
        report.problems.push(format!("{lib}: the legacy import overwrote SwiftUI templates {changed:?} {removed:?}"));
    }
    if legacy_copy.exists() {
        report.problems.push(format!("{lib}: the legacy file was not retired"));
    }
    // A second launch, even with the legacy file restored, imports nothing.
    clone_file(legacy, &legacy_copy);
    let library = Library::<K>::new(lib_dir.clone(), state.clone(), legacy_copy.clone(), true);
    let second = library.load();
    let (created, changed, removed) = snapshot_diff(&after_first, &snapshot(&lib_dir));
    if second.len() != first.len() || !(created.is_empty() && changed.is_empty() && removed.is_empty()) {
        report.problems.push(format!("{lib}: the legacy import ran twice"));
    }
}

#[test]
#[ignore]
fn real_data_templates() {
    use crate::swift_templates::{DevelopKind, MetadataKind, TemplateKind};
    let Some(root) = copy_root() else { return };
    let mut metadata = Report::new("Templates/*.json");
    let mut develop = Report::new("Templates/Develop/*.json");
    let state = root.join("rust-state-real");
    for lib in ["app-support", "icloud"] {
        let dir = root.join(lib).join("Templates");
        let legacy = state.join(MetadataKind::LEGACY_FILE);
        check_template_dir::<MetadataKind>(&mut metadata, lib, &dir, Some(&legacy), |t| {
            t.name.push_str(" renamed")
        });
        let legacy = state.join(DevelopKind::LEGACY_FILE);
        check_template_dir::<DevelopKind>(&mut develop, lib, &dir.join("Develop"), Some(&legacy), |t| {
            t.name.push_str(" renamed")
        });
    }
    metadata.finish();
    develop.finish();
}
