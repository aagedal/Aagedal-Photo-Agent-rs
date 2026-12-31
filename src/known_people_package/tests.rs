use super::*;
use crate::swift_codec::{base64_decode, fem2_encode};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/people_library_v2");
const GOLDEN_CORE: &str = "636f498dba7a9bb357ece23e2f5edcd02997fb4df1acc1e1101eecfd32438e83";
const GOLDEN_REVISION: &str = "12324ae00b79094d239447531d81348e4c6450b7a65fbc329daab261c08025ba";
const GOLDEN_EMBEDDING: &str = "embeddings/cccccccc-cccc-cccc-cccc-cccccccccccc.fem2";

/// SwiftUI's cross-app golden package (`Aagedal Photo Agent Tests/Fixtures/PeopleLibraryV2`,
/// from FTP Sync fixture da3579e), byte for byte.
fn golden_files() -> Files {
    let mut files = Files::new();
    for (path, name) in [
        ("manifest.json", "manifest.json.base64"),
        ("people.json", "people.json.base64"),
        ("editor/photo-agent.json", "editor-photo-agent.json.base64"),
        (GOLDEN_EMBEDDING, "embedding.fem2.base64"),
    ] {
        let text = std::fs::read_to_string(format!("{FIXTURE}/{name}")).unwrap();
        let joined: String = text.split_whitespace().collect();
        files.insert(path.to_string(), base64_decode(&joined).unwrap());
    }
    files
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("apa_kpp_{tag}_{}", FaceId::new()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn unit(i: usize) -> Vec<f32> {
    let mut v = vec![0.0; 512];
    v[i] = 1.0;
    v
}

fn jpeg(shade: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 8, image::Rgb([shade, 40, 90]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

fn sample(i: usize, mode: Option<&str>) -> PersonEmbedding {
    PersonEmbedding {
        id: FaceId::new(),
        feature_print_data: fem2_encode(&unit(i)),
        source_description: Some(format!("IMG_{i}.jpg")),
        added_at: 788_000_000.25 + i as f64,
        recognition_mode: mode.map(str::to_string),
        provenance: Some(crate::face_data_store::current_provenance()),
        extra: Map::new(),
    }
}

fn person(name: &str, samples: Vec<PersonEmbedding>) -> KnownPerson {
    let mut p = KnownPerson::new(name);
    p.created_at = 700_000_000.5;
    p.updated_at = 700_000_100.0;
    p.representative_thumbnail_id = samples.first().map(|s| s.id);
    p.embeddings = samples;
    p
}

#[test]
fn golden_swiftui_package_admits_with_pinned_revisions_and_projection() {
    let files = golden_files();
    let package = admit(&files).expect("SwiftUI golden package admits");
    assert_eq!(package.manifest.core_revision, GOLDEN_CORE);
    assert_eq!(package.manifest.revision, GOLDEN_REVISION);
    // Recomputing the revisions from the declarations reproduces SwiftUI's hashes.
    let m = &package.manifest;
    let core = core_revision(m.schema_version, &m.library_id, m.people_count, m.embedding_count, &m.files);
    assert_eq!(core, GOLDEN_CORE);
    assert_eq!(overall_revision(m.schema_version, &core, m.editor.as_ref()), GOLDEN_REVISION);
    assert_eq!(lower(&m.library_id), "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");

    assert_eq!(package.people.len(), 1);
    let p = &package.people[0];
    assert_eq!(lower(&p.id), "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
    assert_eq!(p.name, "Åda {persons}");
    assert_eq!(p.role.as_deref(), Some(""));
    assert_eq!(p.notes.as_deref(), Some("  Preserve exactly {value}"));
    assert_eq!(p.created_at, -0.125);
    assert_eq!(p.updated_at, 812345678.123456);
    let e = &p.embeddings[0];
    assert_eq!(p.representative_thumbnail_id, Some(e.id));
    assert_eq!(e.feature_print_data, files[GOLDEN_EMBEDDING], "raw FEM2 bytes are kept");
    assert_eq!(e.source_description.as_deref(), Some("/private/source/Å face.jpg"));
    assert_eq!(e.added_at, 42.125);
    assert_eq!(e.recognition_mode.as_deref(), Some("faceClothing"));
    assert!(e.provenance.as_ref().is_some_and(crate::known_people::provenance_is_current));

    // The local record SwiftUI would write for this person reads back the same in Rust.
    let json = serde_json::to_value(p).unwrap();
    assert_eq!(json["createdAt"], json!(-0.125));
    assert_eq!(json["embeddings"][0]["recognitionMode"], "faceClothing");
}

#[test]
fn golden_package_zip_round_trips_in_swiftui_zip_profile() {
    let files = golden_files();
    let zip = encode_zip(&files).unwrap();
    // Entries sorted by path at the root, fixed DOS epoch, STORED, UTF-8 flag, Unix 0600.
    assert_eq!(&zip[0..4], &0x0403_4b50u32.to_le_bytes());
    assert_eq!(u16_at(&zip, 6), 0x800);
    assert_eq!(u16_at(&zip, 8), 0);
    assert_eq!(u16_at(&zip, 12), 0x21);
    let first_name_len = u16_at(&zip, 26) as usize;
    assert_eq!(&zip[30..30 + first_name_len], b"editor/photo-agent.json");
    assert_eq!(decode_zip(&zip).unwrap(), files);
    assert_eq!(encode_zip(&decode_zip(&zip).unwrap()).unwrap(), zip, "deterministic");
}

#[test]
fn rust_export_round_trips_and_is_deterministic() {
    let alice = person("Alice Example", vec![sample(1, Some("vision")), sample(2, None)]);
    let mut bob = person("Bob / Builder", vec![sample(3, Some("faceClothing"))]);
    bob.role = Some("Coach".into());
    bob.notes = Some("Left-handed".into());
    // Rust-only and app-private fields stay local (not part of the format).
    bob.aliases = vec!["Bobby".into()];
    let people = vec![alice.clone(), bob.clone()];
    let thumbs: HashMap<PersonId, Vec<u8>> = HashMap::from([(alice.id, jpeg(10))]);
    let sample_thumbs: HashMap<FaceId, Vec<u8>> =
        HashMap::from([(alice.embeddings[0].id, jpeg(20)), (bob.embeddings[0].id, b"not a jpeg".to_vec())]);
    let library = FaceId::new();
    let exporter = Exporter::current();
    let build = || {
        build_package(
            &people,
            library,
            "2026-12-31T10:20:30.456Z",
            &exporter,
            &|id| thumbs.get(&id).cloned(),
            &|id| sample_thumbs.get(&id).cloned(),
        )
        .unwrap()
    };
    let files = build();
    assert_eq!(build(), files, "same input, same bytes");
    // An invalid thumbnail is left out rather than failing the export.
    assert!(!files.contains_key(&format!("embedding_thumbnails/{}.jpg", lower(&bob.embeddings[0].id))));
    // Paths are lowercase and slashes unescaped.
    let manifest = String::from_utf8(files[MANIFEST].clone()).unwrap();
    assert!(manifest.contains(&format!("\"path\":\"embeddings/{}.fem2\"", lower(&alice.embeddings[0].id))));
    assert!(manifest.contains("\"schemaVersion\":2"));
    assert!(manifest.contains(&format!("\"libraryID\":\"{}\"", lower(&library))));

    let zip = encode_zip(&files).unwrap();
    let back = admit(&decode_zip(&zip).unwrap()).unwrap();
    assert_eq!(back.manifest.library_id, library);
    assert!(back.has_editor);
    let by_id: HashMap<PersonId, &KnownPerson> = back.people.iter().map(|p| (p.id, p)).collect();
    for original in &people {
        let got = by_id[&original.id];
        assert_eq!(got.name, original.name);
        assert_eq!(got.role, original.role);
        assert_eq!(got.notes, original.notes);
        assert_eq!(got.created_at, original.created_at);
        assert_eq!(got.updated_at, original.updated_at);
        assert_eq!(got.representative_thumbnail_id, original.representative_thumbnail_id);
        let mut want: Vec<_> = original.embeddings.iter().map(|e| (e.id, e.feature_print_data.clone(), e.added_at, e.source_description.clone(), e.recognition_mode.clone())).collect();
        let mut have: Vec<_> = got.embeddings.iter().map(|e| (e.id, e.feature_print_data.clone(), e.added_at, e.source_description.clone(), e.recognition_mode.clone())).collect();
        want.sort_by_key(|w| w.0);
        have.sort_by_key(|w| w.0);
        assert_eq!(have, want);
    }
    assert!(by_id[&bob.id].aliases.is_empty());
    assert_eq!(back.person_thumbnails.get(&alice.id), Some(&thumbs[&alice.id]));
    assert_eq!(back.embedding_thumbnails.len(), 1);

    // Directory package round trip.
    let dir = temp_dir("dir");
    let dest = dir.join("Known People.aagedalpeople");
    write_directory(&files, &dest, false).unwrap();
    assert_eq!(read_directory(&dest).unwrap(), files);
    assert!(write_directory(&files, &dest, false).is_err(), "no silent overwrite");
    write_directory(&files, &dest, true).unwrap();
    assert_eq!(read_package(&dest).unwrap().people.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn export_refuses_ineligible_libraries_like_swiftui() {
    let ok = person("A", vec![sample(1, None)]);
    let library = FaceId::new();
    let exporter = Exporter::current();
    let try_build = |people: &[KnownPerson]| {
        build_package(people, library, "2026-12-31T10:20:30.456Z", &exporter, &|_| None, &|_| None)
    };
    let mut no_samples = ok.clone();
    no_samples.embeddings.clear();
    assert!(try_build(&[no_samples]).unwrap_err().to_string().contains("no face examples"));
    let mut legacy = ok.clone();
    legacy.embeddings[0].provenance = None;
    assert!(try_build(&[legacy]).unwrap_err().to_string().contains("Re-enroll"));
    let mut short = ok.clone();
    short.embeddings[0].feature_print_data = fem2_encode(&[1.0; 64]);
    assert!(try_build(&[short]).unwrap_err().to_string().contains("FEM2"));
    let mut unnormalised = ok.clone();
    unnormalised.embeddings[0].feature_print_data = fem2_encode(&vec![1.0; 512]);
    assert!(try_build(&[unnormalised]).is_err());
    // An empty library is a valid package (it replaces with an empty library).
    let empty = try_build(&[]).unwrap();
    assert!(admit(&empty).unwrap().people.is_empty());
}

#[test]
fn admission_is_strict_about_tampering_and_foreign_contracts() {
    let golden = golden_files();
    // Changed bytes fail their hash.
    let mut tampered = golden.clone();
    tampered.get_mut("people.json").unwrap().push(b' ');
    assert!(admit(&tampered).is_err());
    // Undeclared files are refused.
    let mut extra = golden.clone();
    extra.insert(format!("thumbnails/{}.jpg", "dddddddd-dddd-dddd-dddd-dddddddddddd"), jpeg(1));
    assert!(admit(&extra).is_err());
    // Another model or embedding version is refused at the manifest.
    let manifest = String::from_utf8(golden["manifest.json"].clone()).unwrap();
    let mut foreign = golden.clone();
    foreign.insert("manifest.json".into(), manifest.replace("AuraFace-v1/glintr100", "AuraFace-v2/glintr100").into_bytes());
    assert!(admit(&foreign).unwrap_err().to_string().contains("different face model"));
    let mut other_version = golden.clone();
    other_version.insert("manifest.json".into(), manifest.replace("\"embeddingSpaceVersion\" : 3", "\"embeddingSpaceVersion\" : 4").into_bytes());
    assert!(admit(&other_version).is_err());
    // A duplicate JSON key is refused even though serde would keep the last value.
    let mut duplicate = golden.clone();
    duplicate.insert("manifest.json".into(), manifest.replacen("{", "{\n  \"peopleCount\" : 1,", 1).into_bytes());
    assert!(admit(&duplicate).unwrap_err().to_string().contains("duplicate"));
    // A changed revision is refused.
    let mut revision = golden.clone();
    revision.insert("manifest.json".into(), manifest.replace(GOLDEN_REVISION, &"0".repeat(64)).into_bytes());
    assert!(admit(&revision).is_err());
}

#[test]
fn zip_reader_refuses_other_zip_profiles() {
    let files = golden_files();
    let zip = encode_zip(&files).unwrap();
    // DEFLATE (method 8) in the central directory.
    let mut deflated = zip.clone();
    let central = u32_at(&zip, zip.len() - 22 + 16) as usize;
    deflated[central + 10] = 8;
    assert!(decode_zip(&deflated).is_err());
    // A wrapper folder prefix (a re-zipped package) is refused.
    let wrapped: Vec<(String, Option<Vec<u8>>)> =
        files.iter().map(|(p, b)| (format!("Known People/{p}"), Some(b.clone()))).collect();
    assert!(decode_zip(&write_plain_zip(&wrapped)).is_err());
    // Truncation.
    assert!(decode_zip(&zip[..zip.len() - 1]).is_err());
}

#[test]
fn import_prompt_mirrors_swiftui_copy() {
    let package = admit(&golden_files()).unwrap();
    let (title, message) = import_prompt(&package, None, 3, 9);
    assert_eq!(title, "Replace Untracked Local Data?");
    assert!(message.contains("Current: 3 people, 9 face samples\nLibrary ID: Untracked"));
    assert!(message.contains("Incoming: 1 person, 1 face sample\nLibrary ID: AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA"));
    let (title, _) = import_prompt(&package, Some(package.manifest.library_id), 1, 1);
    assert_eq!(title, "Replace This People Library?");
    let (title, _) = import_prompt(&package, Some(FaceId::new()), 1, 1);
    assert_eq!(title, "Replace with a Different People Library?");
    let empty = admit(&build_package(&[], FaceId::new(), "2026-12-31T10:20:30.456Z", &Exporter::current(), &|_| None, &|_| None).unwrap()).unwrap();
    let (title, message) = import_prompt(&empty, None, 1, 1);
    assert_eq!(title, "Replace Untracked Data with an Empty Library?");
    assert!(message.contains("The incoming library is empty."));
}

#[test]
fn library_identity_is_stable_and_follows_imports() {
    let dir = temp_dir("identity");
    let file = dir.join("ids.json");
    let root = dir.join("KnownPeople");
    std::fs::create_dir_all(&root).unwrap();
    let first = library_id_for_export_in(&file, &root);
    assert_eq!(library_id_for_export_in(&file, &root), first, "no identity fork per export");
    let imported = FaceId::new();
    remember_library_id_in(&file, &root, imported);
    assert_eq!(current_library_id_in(&file, &root), Some(imported));
    // SwiftUI's managed state wins.
    let managed = FaceId::new();
    std::fs::write(root.join(MANAGED_STATE), format!("{{\"libraryID\":\"{}\"}}", lower(&managed))).unwrap();
    assert_eq!(current_library_id_in(&file, &root), Some(managed));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn replace_library_swaps_the_whole_store() {
    let root = temp_dir("replace");
    let mut db = KnownPeopleDatabase::load_from(&root);
    let old = person("Old Person", vec![sample(5, None)]);
    let kept = person("Kept Person", vec![sample(6, None)]);
    db.people = vec![old.clone(), kept.clone()];
    db.queue_person_thumbnail(old.id, jpeg(1));
    db.save().unwrap();
    // An earlier deletion of a person the package brings back.
    let returning = person("Returning", vec![sample(7, None)]);
    std::fs::write(root.join("people").join(format!("{}.deleted", returning.id)), "{}").unwrap();

    let library = FaceId::new();
    let incoming = vec![kept.clone(), returning.clone()];
    let thumbs = HashMap::from([(returning.id, jpeg(2))]);
    let files = build_package(&incoming, library, "2026-12-31T10:20:30.456Z", &Exporter::current(), &|id| thumbs.get(&id).cloned(), &|_| None).unwrap();
    let package = admit(&files).unwrap();
    db.replace_library(package.people, package.person_thumbnails, package.embedding_thumbnails).unwrap();

    let reloaded = KnownPeopleDatabase::load_from(&root);
    let mut names: Vec<&str> = reloaded.people.iter().map(|p| p.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Kept Person", "Returning"]);
    assert!(!root.join("people").join(format!("{}.json", old.id)).exists());
    assert!(!root.join("thumbnails").join(format!("{}.jpg", old.id)).exists());
    assert!(root.join("thumbnails").join(format!("{}.jpg", returning.id)).exists());
    assert!(std::fs::read_dir(root.join("people")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".deleted")));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn legacy_zip_round_trips_and_only_adds_unseen_uuids() {
    let src_root = temp_dir("legacy_src");
    let mut src = KnownPeopleDatabase::load_from(&src_root);
    let mut a = person("Ada", vec![sample(1, Some("vision"))]);
    a.negative_examples = Some(vec![]);
    a.person_names_link = Some(json!({"name": "Ada", "path": ["Team"]}));
    let b = person("Ben", vec![sample(2, None)]);
    src.people = vec![a.clone(), b.clone()];
    src.queue_person_thumbnail(a.id, jpeg(3));
    src.queue_embedding_thumbnail(b.embeddings[0].id, jpeg(4));
    src.save().unwrap();
    let zip = export_legacy_zip(&src).unwrap();

    let payload = parse_legacy_zip(&zip).unwrap();
    assert_eq!(payload.people.len(), 2);
    assert_eq!(payload.people[0].person_names_link, a.person_names_link, "full records travel");
    assert_eq!(payload.person_thumbnails.get(&a.id), Some(&jpeg(3)));
    assert_eq!(payload.embedding_thumbnails.get(&b.embeddings[0].id), Some(&jpeg(4)));

    // Destination already has Ben (renamed) and a tombstone for a third person.
    let dst_root = temp_dir("legacy_dst");
    let mut dst = KnownPeopleDatabase::load_from(&dst_root);
    let mut renamed = b.clone();
    renamed.name = "Benjamin".into();
    dst.people = vec![renamed];
    dst.save().unwrap();
    let c = person("Cleo", vec![sample(3, None)]);
    std::fs::write(dst_root.join("people").join(format!("{}.deleted", c.id)), "{}").unwrap();
    let mut payload = payload;
    payload.people.push(c.clone());
    let added = import_legacy(&mut dst, payload).unwrap();
    assert_eq!(added, 1, "only Ada is new; Ben exists and Cleo was deleted");
    let reloaded = KnownPeopleDatabase::load_from(&dst_root);
    assert_eq!(reloaded.person(b.id).unwrap().name, "Benjamin", "renames are not restored");
    assert!(reloaded.person(a.id).is_some());
    assert!(dst_root.join("thumbnails").join(format!("{}.jpg", a.id)).exists());
    let _ = std::fs::remove_dir_all(src_root);
    let _ = std::fs::remove_dir_all(dst_root);
}

/// A Legacy ZIP as SwiftUI writes it: `ditto -c -k --keepParent` compresses with DEFLATE, adds
/// folder entries and AppleDouble `__MACOSX/._*` metadata.
#[test]
fn reads_a_ditto_style_legacy_zip() {
    use std::io::Write;
    let p = person("Dita", vec![sample(9, Some("vision"))]);
    let people = crate::swift_json::to_vec_pretty_sorted(&Value::Array(vec![serde_json::to_value(&p).unwrap()]));
    let folder = "6F0E7C1A-1111-2222-3333-444455556666";
    let entries: Vec<(String, Vec<u8>)> = vec![
        (format!("{folder}/manifest.json"), br#"{"version":"1.0","macOSVersion":"Version 26.1","createdAt":788000000.5,"peopleCount":1,"embeddingCount":1}"#.to_vec()),
        (format!("{folder}/people.json"), people),
        (format!("__MACOSX/{folder}/._people.json"), vec![0, 5, 22, 7]),
        (format!("{folder}/thumbnails/{}.jpg", p.id), jpeg(7)),
    ];
    let mut local = Vec::new();
    let mut central = Vec::new();
    for (name, data) in &entries {
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(data).unwrap();
        let compressed = enc.finish().unwrap();
        let offset = local.len() as u32;
        push32(&mut local, 0x0403_4b50);
        push16(&mut local, 20);
        push16(&mut local, 8); // data descriptor flag, as ditto streams
        push16(&mut local, 8);
        push16(&mut local, 0);
        push16(&mut local, 0);
        push32(&mut local, 0);
        push32(&mut local, 0);
        push32(&mut local, 0);
        push16(&mut local, name.len() as u32);
        push16(&mut local, 0);
        local.extend_from_slice(name.as_bytes());
        local.extend_from_slice(&compressed);
        push32(&mut local, 0x0807_4b50);
        push32(&mut local, crc32(data));
        push32(&mut local, compressed.len() as u32);
        push32(&mut local, data.len() as u32);
        push32(&mut central, 0x0201_4b50);
        push16(&mut central, 0x0315);
        push16(&mut central, 20);
        push16(&mut central, 8);
        push16(&mut central, 8);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push32(&mut central, crc32(data));
        push32(&mut central, compressed.len() as u32);
        push32(&mut central, data.len() as u32);
        push16(&mut central, name.len() as u32);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push16(&mut central, 0);
        push32(&mut central, (S_IFREG | 0o644) << 16);
        push32(&mut central, offset);
        central.extend_from_slice(name.as_bytes());
    }
    let offset = local.len() as u32;
    let size = central.len() as u32;
    local.extend_from_slice(&central);
    push32(&mut local, 0x0605_4b50);
    push16(&mut local, 0);
    push16(&mut local, 0);
    push16(&mut local, entries.len() as u32);
    push16(&mut local, entries.len() as u32);
    push32(&mut local, size);
    push32(&mut local, offset);
    push16(&mut local, 0);

    let payload = parse_legacy_zip(&local).unwrap();
    assert_eq!(payload.people.len(), 1);
    assert_eq!(payload.people[0].id, p.id);
    assert_eq!(payload.people[0].embeddings[0].feature_print_data, p.embeddings[0].feature_print_data);
    assert_eq!(payload.person_thumbnails.get(&p.id), Some(&jpeg(7)));
}

#[test]
fn legacy_zip_needs_one_unambiguous_people_json() {
    let one = |dir: &str| (format!("{dir}/people.json"), Some(b"[]".to_vec()));
    assert!(parse_legacy_zip(&write_plain_zip(&[one("A")])).unwrap().people.is_empty());
    let err = parse_legacy_zip(&write_plain_zip(&[one("A"), one("B")])).unwrap_err();
    assert!(err.to_string().contains("multiple folders"));
    let err = parse_legacy_zip(&write_plain_zip(&[("A/other.json".into(), Some(b"{}".to_vec()))])).unwrap_err();
    assert!(err.to_string().contains("missing people.json"));
    // Root-level people.json wins.
    assert!(parse_legacy_zip(&write_plain_zip(&[("people.json".into(), Some(b"[]".to_vec())), one("A")])).is_ok());
    // Traversal is refused.
    assert!(parse_legacy_zip(&write_plain_zip(&[("../people.json".into(), Some(b"[]".to_vec()))])).is_err());
}
