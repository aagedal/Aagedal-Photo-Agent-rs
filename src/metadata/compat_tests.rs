//! Interoperability tests against Photo Agent for Mac (SwiftUI) data, using the synthetic
//! fixtures in `tests/fixtures/swift_compat/`. Every test works on copies in a temp folder.

use super::*;
use crate::edits::EditSettings;
use crate::test_support::TempDir;

const RAW_JPEG_PAIR_STEM: &str =
    include_str!("../../tests/fixtures/swift_compat/raw_jpeg_pair_stem.xmp");

fn write_test_jpeg(path: &Path) {
    let img = image::RgbImage::from_pixel(16, 12, image::Rgb([120, 180, 220]));
    img.save_with_format(path, image::ImageFormat::Jpeg)
        .expect("encode jpeg");
}

#[test]
fn raw_jpeg_pair_stem_sidecar_develop_belongs_to_the_raw() {
    let tmp = TempDir::new("pair");
    let jpg = tmp.join("IMG_0001.JPG");
    let raw = tmp.join("IMG_0001.CR3");
    let stem = tmp.join("IMG_0001.xmp");
    write_test_jpeg(&jpg);
    std::fs::write(&raw, b"synthetic raw placeholder").unwrap();
    std::fs::write(&stem, RAW_JPEG_PAIR_STEM).unwrap();

    // The JPEG takes the shared descriptive record but not the RAW's develop block.
    let jpeg_bundle = read_metadata(&jpg);
    assert_eq!(jpeg_bundle.metadata.headline, "Synthetic pair headline");
    assert!(jpeg_bundle.edits.as_ref().is_none_or(|e| e.is_identity()));
    let raw_bundle = read_metadata(&raw);
    assert!((raw_bundle.edits.as_ref().unwrap().exposure - -0.39).abs() < 1e-6);

    // A develop edit on the JPEG lands in the JPEG; the stem sidecar only gets descriptive fields.
    let mut meta = jpeg_bundle.metadata.clone();
    meta.headline = "Edited on the JPEG".to_string();
    let edits = EditSettings {
        exposure: 0.5,
        ..Default::default()
    };
    write_metadata(&jpg, &meta, Some(&edits)).unwrap();
    let stem_after = std::fs::read_to_string(&stem).unwrap();
    assert!(stem_after.contains("Edited on the JPEG"));
    assert!(stem_after.contains("-0.39"), "RAW exposure must survive:\n{stem_after}");
    assert!(stem_after.contains("4430"), "RAW white balance must survive:\n{stem_after}");

    let jpeg_after = read_metadata(&jpg);
    assert!((jpeg_after.edits.as_ref().unwrap().exposure - 0.5).abs() < 1e-6);
    let raw_after = read_metadata(&raw);
    assert_eq!(raw_after.metadata.headline, "Edited on the JPEG");
    assert!((raw_after.edits.as_ref().unwrap().exposure - -0.39).abs() < 1e-6);
}

#[test]
fn sidecar_only_develop_change_beside_a_raw_is_refused_before_writing() {
    let tmp = TempDir::new("pair_heic");
    let heic = tmp.join("A.HEIC");
    let stem = tmp.join("A.xmp");
    std::fs::write(&heic, b"synthetic heic placeholder").unwrap();
    std::fs::write(tmp.join("A.NEF"), b"synthetic raw placeholder").unwrap();
    std::fs::write(&stem, RAW_JPEG_PAIR_STEM).unwrap();

    // A descriptive save with no develop change goes through and keeps the RAW's block.
    let mut meta = read_metadata(&heic).metadata;
    meta.headline = "Descriptive only".to_string();
    write_metadata(&heic, &meta, Some(&EditSettings::default())).unwrap();
    let saved = std::fs::read_to_string(&stem).unwrap();
    assert!(saved.contains("Descriptive only"));
    assert!(saved.contains("-0.39"));

    // A develop change has nowhere to go but the RAW's sidecar: refused, nothing written.
    let before = std::fs::read(&stem).unwrap();
    let err = write_metadata(
        &heic,
        &meta,
        Some(&EditSettings {
            exposure: 1.0,
            ..Default::default()
        }),
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .starts_with("A.HEIC shares A.xmp with its RAW file A.NEF."),
        "{err}"
    );
    assert_eq!(std::fs::read(&stem).unwrap(), before);
}

const SWIFTUI_DEVELOP_MASKS: &str =
    include_str!("../../tests/fixtures/swift_compat/swiftui_develop_masks.xmp");

/// The `<tag>…</tag>` element of `xml`, verbatim.
fn element<'a>(xml: &'a str, tag: &str) -> &'a str {
    let start = xml
        .find(&format!("<{tag}>"))
        .unwrap_or_else(|| panic!("no <{tag}> in:\n{xml}"));
    let close = format!("</{tag}>");
    let end = xml[start..].find(&close).expect("closing tag") + start + close.len();
    &xml[start..end]
}

fn raw_with_sidecar(label: &str, xmp: &str) -> (TempDir, PathBuf, PathBuf) {
    let tmp = TempDir::new(label);
    let raw = tmp.join("IMG_0100.CR3");
    let xmp_path = tmp.join("IMG_0100.xmp");
    std::fs::write(&raw, b"synthetic raw placeholder").unwrap();
    std::fs::write(&xmp_path, xmp).unwrap();
    (tmp, raw, xmp_path)
}

#[test]
fn swiftui_develop_is_read_from_crs_and_aaphoto() {
    let (_tmp, raw, _) = raw_with_sidecar("swift_read", SWIFTUI_DEVELOP_MASKS);
    let e = read_metadata(&raw).edits.expect("develop settings");
    assert!((e.exposure - -0.39).abs() < 1e-6);
    assert_eq!(e.contrast, 18.0);
    assert_eq!(e.highlights, -40.0);
    assert_eq!(e.hsl[0].saturation, 10.0); // Red
    assert_eq!(e.hsl[1].saturation, 7.0); // Orange (Rust-only channel)
    assert_eq!(e.density, 15.0);
    assert_eq!(e.grain_amount, 12.0);
    assert_eq!(e.grain_size, 30.0);
    // Absolute 4430 K / +24 tint, relative to the 5500 K reference (no AsShotTemperature).
    let expected_temp = (1_000_000.0 / 5500.0 - 1_000_000.0 / 4430.0) / 1.5;
    assert!((e.temperature - expected_temp).abs() < 1e-3, "{}", e.temperature);
    assert!((e.tint - 16.0).abs() < 1e-4);
    let notice = crate::develop_fidelity::develop_notice(&e).expect("SwiftUI-only notice");
    for part in ["Skin Tone", "SDR"] {
        assert!(notice.contains(part), "{notice}");
    }
    // Masks, the watermark and the anonymizer are this app's layers now.
    assert_eq!(e.layers.len(), 2);
    assert_eq!(e.layers[0].kind, crate::edits::MaskKind::Radial);
    assert!((e.layers[0].exposure - 1.6).abs() < 1e-6);
    assert_eq!(e.layers[1].kind, crate::edits::MaskKind::Linear);
    assert!((e.layers[1].opacity - 0.5).abs() < 1e-6);
    assert_eq!(e.watermarks.iter().filter(|w| w.library.is_some()).count(), 1);
    assert!(e.anonymizer.is_some());
    for part in ["unsupported kind", "unreadable watermark", "anonymizer"] {
        assert!(!notice.contains(part), "{notice}");
    }
    // Its asset isn't in this test's (empty) Watermarks library.
    assert!(notice.contains("1 watermark missing from the library"), "{notice}");
    assert!(!e.xmp_provenance.data().unwrap().external_edit);
}

#[test]
fn rust_exposure_edit_preserves_swiftui_develop_byte_for_byte() {
    let (_tmp, raw, xmp_path) = raw_with_sidecar("swift_preserve", SWIFTUI_DEVELOP_MASKS);
    let bundle = read_metadata(&raw);
    let mut e = bundle.edits.clone().unwrap();
    e.exposure = 0.5;
    write_metadata(&raw, &bundle.metadata, Some(&e)).unwrap();

    let out = std::fs::read_to_string(&xmp_path).unwrap();
    assert!(out.contains("crs:Exposure2012=\"+0.50\""), "{out}");
    for tag in [
        "crs:MaskGroupBasedCorrections",
        "ns1:WatermarkLayers",
        "ns1:LayerOrder",
        "crs:ToneCurvePV2012",
    ] {
        assert_eq!(element(&out, tag), element(SWIFTUI_DEVELOP_MASKS, tag), "{tag}");
    }
    for kept in [
        "crs:HueAdjustmentSkinTone=\"+5\"",
        "crs:SDRBrightness=\"+10\"",
        "crs:Temperature=\"4430\"",
        "crs:Tint=\"+24\"",
        "crs:WhiteBalance=\"Custom\"",
        "crs:Contrast2012=\"+18\"",
        "crs:LensProfileEnable=\"1\"",
        "crs:CompatibleVersion=\"234881024\"",
        "crs:Version=\"15.4\"",
        "crs:ProcessVersion=\"15.4\"",
        "ns1:GlobalDensity=\"+15\"",
        "ns1:FilmGrain=\"12.0\"",
        "ns1:AnonymizerAmount=\"40.0\"",
        "apa:FutureThing=\"keep-me\"",
    ] {
        assert!(out.contains(kept), "missing {kept}:\n{out}");
    }
    assert!(out.contains("apa:CrsDigest=\""));
    assert!(!out.contains("apa:Exposure="), "no shadowing apa mirror:\n{out}");
    assert!(!out.contains("IncrementalTemperature"));

    let again = read_metadata(&raw).edits.unwrap();
    assert!((again.exposure - 0.5).abs() < 1e-6);
    assert_eq!(again.contrast, 18.0);
    assert!(!again.xmp_provenance.data().unwrap().external_edit);
}

#[test]
fn swiftui_edit_after_a_rust_save_is_detected_and_survives_the_next_rust_save() {
    let (_tmp, raw, xmp_path) = raw_with_sidecar("swift_concurrent", SWIFTUI_DEVELOP_MASKS);
    let bundle = read_metadata(&raw);
    let mut e = bundle.edits.clone().unwrap();
    e.exposure = 0.5;
    write_metadata(&raw, &bundle.metadata, Some(&e)).unwrap();

    // Photo Agent for Mac changes Contrast in the same sidecar.
    let on_disk = std::fs::read_to_string(&xmp_path).unwrap();
    std::fs::write(
        &xmp_path,
        on_disk.replace("crs:Contrast2012=\"+18\"", "crs:Contrast2012=\"+30\""),
    )
    .unwrap();
    let seen = read_metadata(&raw).edits.unwrap();
    assert_eq!(seen.contrast, 30.0);
    assert!(seen.xmp_provenance.data().unwrap().external_edit);

    // The Rust app, still holding its older copy, changes Highlights: Contrast stays SwiftUI's.
    e.highlights = -10.0;
    write_metadata(&raw, &bundle.metadata, Some(&e)).unwrap();
    let out = std::fs::read_to_string(&xmp_path).unwrap();
    assert!(out.contains("crs:Contrast2012=\"+30\""), "{out}");
    assert!(out.contains("crs:Highlights2012=\"-10\""), "{out}");
    assert!(out.contains("crs:Exposure2012=\"+0.50\""), "{out}");
}

#[test]
fn a_value_changed_and_changed_back_is_written_both_times() {
    let (_tmp, raw, xmp_path) = raw_with_sidecar("swift_revert", SWIFTUI_DEVELOP_MASKS);
    let bundle = read_metadata(&raw);
    let mut e = bundle.edits.clone().unwrap();
    e.exposure = 0.5;
    write_metadata(&raw, &bundle.metadata, Some(&e)).unwrap();
    e.exposure = -0.39;
    write_metadata(&raw, &bundle.metadata, Some(&e)).unwrap();
    let out = std::fs::read_to_string(&xmp_path).unwrap();
    assert!(out.contains("crs:Exposure2012=\"-0.39\""), "{out}");
}

#[test]
fn descriptive_save_with_unchanged_develop_leaves_develop_untouched() {
    let (_tmp, raw, xmp_path) = raw_with_sidecar("swift_descriptive", SWIFTUI_DEVELOP_MASKS);
    let bundle = read_metadata(&raw);
    let mut meta = bundle.metadata.clone();
    meta.headline = "New headline".to_string();
    write_metadata(&raw, &meta, bundle.edits.as_ref()).unwrap();
    let out = std::fs::read_to_string(&xmp_path).unwrap();
    assert!(out.contains("New headline"));
    assert!(out.contains("crs:Exposure2012=\"-0.39\""));
    // No develop write happened, so nothing was re-encoded and no digest was added.
    assert!(!out.contains("apa:CrsDigest"));
    assert!(!out.contains("aaphoto:"), "{out}");
}

#[test]
fn hsl_keeps_skin_tone_and_the_acr_hue_scale() {
    let (_tmp, raw, xmp_path) = raw_with_sidecar("swift_hsl", SWIFTUI_DEVELOP_MASKS);
    let bundle = read_metadata(&raw);
    let mut e = bundle.edits.clone().unwrap();
    e.hsl[0].hue = 20.0;
    write_metadata(&raw, &bundle.metadata, Some(&e)).unwrap();
    let out = std::fs::read_to_string(&xmp_path).unwrap();
    // Same unit in both apps (no ×4 scaling); SwiftUI's SkinTone channel is left alone.
    assert!(out.contains("crs:HueAdjustmentRed=\"+20\""), "{out}");
    assert!(out.contains("crs:SaturationAdjustmentRed=\"+10\""), "{out}");
    assert!(out.contains("crs:SaturationAdjustmentOrange=\"+7\""), "{out}");
    assert!(out.contains("crs:HueAdjustmentSkinTone=\"+5\""), "{out}");
}

const LEGACY_RUST_PACKET: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Aagedal Photo Agent Rust">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmlns:apa="https://aagedal.me/ns/photo-agent/1.0/"
    crs:Version="16.0"
    crs:ProcessVersion="11.0"
    crs:HasSettings="True"
    crs:Exposure2012="0.80"
    crs:Contrast2012="7"
    crs:IncrementalTemperature="-4"
    crs:IncrementalTint="1"
    apa:Exposure="0.803"
    apa:Contrast="7.00"
    apa:Temperature="-4.00"
    apa:Tint="1.00"
    apa:Density="12.00"
    apa:RotationQuarterTurns="1">
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

#[test]
fn untouched_legacy_rust_packet_keeps_its_precise_apa_values() {
    let e = xmp::parse_xmp(LEGACY_RUST_PACKET).edits.unwrap();
    assert!((e.exposure - 0.803).abs() < 1e-6);
    assert_eq!(e.density, 12.0);
    assert_eq!(e.rotation_quarter_turns, 1);
    assert!(e.xmp_provenance.data().unwrap().legacy_rust_packet);
}

#[test]
fn legacy_apa_mirror_no_longer_shadows_a_swiftui_edit() {
    // Photo Agent for Mac re-serialized the packet (no Rust xmptk) and changed exposure.
    let swiftui_touched = LEGACY_RUST_PACKET
        .replace(" x:xmptk=\"Aagedal Photo Agent Rust\"", "")
        .replace("crs:Exposure2012=\"0.80\"", "crs:Exposure2012=\"+1.20\"");
    let e = xmp::parse_xmp(&swiftui_touched).edits.unwrap();
    assert!((e.exposure - 1.2).abs() < 1e-6, "crs wins over the stale apa:Exposure");
    assert_eq!(e.contrast, 7.0);
    assert_eq!(e.density, 0.0, "absent aaphoto:GlobalDensity means default, as in SwiftUI");
    assert_eq!(e.rotation_quarter_turns, 1, "Rust-only apa fields still apply");
    assert!(e.xmp_provenance.data().unwrap().external_edit);

    // Even a descriptive-only save drops the stale mirrors and stamps a digest.
    let rewritten =
        xmp::serialize_xmp_preserving(Some(&swiftui_touched), &PhotoMetadata::default(), None);
    assert!(!rewritten.contains("apa:Exposure="), "{rewritten}");
    assert!(!rewritten.contains("apa:Density="), "{rewritten}");
    assert!(rewritten.contains("apa:RotationQuarterTurns=\"1\""));
    assert!(rewritten.contains("apa:CrsDigest=\""));
    assert!(rewritten.contains("crs:Exposure2012=\"+1.20\""));
    let reread = xmp::parse_xmp(&rewritten).edits.unwrap();
    assert!((reread.exposure - 1.2).abs() < 1e-6);
    assert!(!reread.xmp_provenance.data().unwrap().external_edit);
}

#[test]
fn raw_white_balance_is_written_as_absolute_kelvin() {
    let plain = RAW_JPEG_PAIR_STEM
        .replace("   crs:Temperature=\"4430\"\n", "")
        .replace("   crs:Tint=\"+24\"\n", "")
        .replace("   crs:WhiteBalance=\"Custom\"\n", "");
    let (_tmp, raw, xmp_path) = raw_with_sidecar("raw_wb", &plain);
    let bundle = read_metadata(&raw);
    let mut e = bundle.edits.clone().unwrap();
    assert_eq!(e.temperature, 0.0);
    e.temperature = 10.0;
    write_metadata(&raw, &bundle.metadata, Some(&e)).unwrap();
    let out = std::fs::read_to_string(&xmp_path).unwrap();
    assert!(out.contains("crs:WhiteBalance=\"Custom\""), "{out}");
    assert!(out.contains("crs:Temperature=\"5995\""), "{out}");
    assert!(!out.contains("crs:Tint="), "untouched tint stays as shot:\n{out}");
    assert!(!out.contains("IncrementalTemperature"), "{out}");
    let again = read_metadata(&raw).edits.unwrap();
    assert!((again.temperature - 10.0).abs() < 0.05, "{}", again.temperature);

    e.temperature = 0.0;
    write_metadata(&raw, &bundle.metadata, Some(&e)).unwrap();
    let out = std::fs::read_to_string(&xmp_path).unwrap();
    assert!(out.contains("crs:WhiteBalance=\"As Shot\""), "{out}");
    assert!(!out.contains("crs:Temperature="), "{out}");
}

#[test]
fn non_raw_white_balance_stays_incremental() {
    let tmp = TempDir::new("jpeg_wb");
    let jpg = tmp.join("A.jpg");
    write_test_jpeg(&jpg);
    let e = EditSettings {
        temperature: 12.0,
        tint: -3.0,
        ..Default::default()
    };
    write_metadata(&jpg, &PhotoMetadata::default(), Some(&e)).unwrap();
    let embedded = jpeg::read_jpeg_metadata(&jpg).unwrap().edits.unwrap();
    assert_eq!(embedded.temperature, 12.0);
    assert_eq!(embedded.tint, -3.0);
    let bytes = std::fs::read(&jpg).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("crs:IncrementalTemperature=\"+12\""));
    assert!(!text.contains("crs:Temperature="));
}

#[test]
fn angled_crop_round_trips_through_a_sidecar_and_is_preserved_when_untouched() {
    let tmp = TempDir::new("crop_angle");
    let jpg = tmp.join("C.jpg");
    write_test_jpeg(&jpg); // 16×12, orientation 1
    let stem = tmp.join("C.xmp");
    let with_crop = RAW_JPEG_PAIR_STEM.replace(
        "   crs:Version=\"15.4\"\n",
        "   crs:Version=\"15.4\"\n   crs:HasCrop=\"True\"\n   crs:CropTop=\"0.180000\"\n   crs:CropLeft=\"0.120000\"\n   crs:CropBottom=\"0.820000\"\n   crs:CropRight=\"0.880000\"\n   crs:CropAngle=\"8.500000\"\n",
    );
    std::fs::write(&stem, &with_crop).unwrap();

    let bundle = read_metadata(&jpg);
    let e = bundle.edits.clone().unwrap();
    assert!((e.straighten_degrees - -8.5).abs() < 1e-4);
    let geom = develop_xmp::DevelopGeometry {
        sensor_w: 16,
        sensor_h: 12,
        orientation: 1,
    };
    let acr = develop_xmp::rust_to_acr(&e, Some(geom));
    assert!((acr.rect.top - 0.18).abs() < 1e-5 && (acr.rect.right - 0.88).abs() < 1e-5);
    assert!((acr.angle - 8.5).abs() < 1e-6);

    // An unrelated edit keeps the crop bytes exactly.
    let mut changed = e.clone();
    changed.exposure = 0.3;
    write_metadata(&jpg, &bundle.metadata, Some(&changed)).unwrap();
    let out = std::fs::read_to_string(&stem).unwrap();
    assert!(out.contains("crs:CropTop=\"0.180000\"") && out.contains("crs:CropAngle=\"8.500000\""));

    // Changing the straighten re-encodes the crop the SwiftUI/ACR way.
    changed.straighten_degrees = -4.0;
    write_metadata(&jpg, &bundle.metadata, Some(&changed)).unwrap();
    let out = std::fs::read_to_string(&stem).unwrap();
    assert!(out.contains("crs:CropAngle=\"4.000000\""), "{out}");
    assert!(out.contains("crs:CropConstrainToWarp=\"0\""));
    assert!(out.contains("crs:CropConstrainToUnitSquare=\"1\""));
    let reread = read_metadata(&jpg).edits.unwrap();
    assert!((reread.straighten_degrees - -4.0).abs() < 1e-4);
    assert!((reread.crop.x - changed.crop.x).abs() < 1e-4);
    assert!((reread.crop.w - changed.crop.w).abs() < 1e-4);
}

// ---------------------------------------------------------------------------------------------
// D13: write-mode preset and pending changes
// ---------------------------------------------------------------------------------------------

const SWIFT_PENDING_SIDECAR: &str =
    include_str!("../../tests/fixtures/swift_compat/pending_changes.meta.json");

fn meta_json(photo: &Path) -> serde_json::Value {
    let path = crate::metadata_sidecar::sidecar_path(photo).unwrap();
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn swiftui_pending_edits_show_as_the_photos_metadata_and_a_write_clears_the_flag() {
    let tmp = TempDir::new("pending_swift");
    let jpg = tmp.join("IMG_2001.JPG");
    write_test_jpeg(&jpg);
    let dir = tmp.join(".photo_metadata");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("IMG_2001.JPG.meta.json"), SWIFT_PENDING_SIDECAR).unwrap();

    // The file has nothing yet; the pending record is what the user sees.
    let shown = read_metadata(&jpg).metadata;
    assert_eq!(shown.headline, "Pending headline from the Mac");
    assert_eq!(shown.keywords, vec!["harbour", "rain"]);
    assert_eq!(shown.location_created.city, "Bergen");
    assert_eq!(shown.rating, 3);
    assert!(crate::pending_metadata::has_pending(&jpg));

    // Write All Pending puts it in the file (Professional: JPEG embeds) and clears the flag.
    let summary = crate::pending_metadata::write_all_pending(&[jpg.clone()], true);
    assert_eq!(summary.written, vec![jpg.clone()], "{summary:?}");
    let in_file = read_metadata_unlocked(&jpg).metadata;
    assert_eq!(in_file.headline, "Pending headline from the Mac");
    assert_eq!(in_file.keywords, vec!["harbour", "rain"]);
    let sidecar = meta_json(&jpg);
    assert_eq!(sidecar["pendingChanges"], false);
    assert_eq!(sidecar["metadata"]["title"], "Pending headline from the Mac");
    assert_eq!(sidecar["imageMetadataSnapshot"]["title"], "Pending headline from the Mac");
    // SwiftUI data this app doesn't model is kept.
    assert_eq!(sidecar["futureSidecarKey"]["kept"], true);
    assert_eq!(sidecar["metadata"]["captureDate"], "2026-11-30T18:04:11");
    assert_eq!(sidecar["metadata"]["digitalSourceType"], "computationalCapture");
    assert_eq!(sidecar["history"][0]["eventID"], "9B0C1D2E-3F40-4A5B-8C6D-7E8F90A1B2C3");
    assert!(crate::pending_metadata::photos_with_pending(tmp.path()).is_empty());
}

#[test]
fn history_only_keeps_the_file_untouched_until_write_all_pending() {
    let tmp = TempDir::new("pending_history_only");
    let jpg = tmp.join("IMG_2002.JPG");
    write_test_jpeg(&jpg);
    let original = std::fs::read(&jpg).unwrap();
    let mut meta = read_metadata(&jpg).metadata;
    meta.headline = "Saved to history".into();
    meta.keywords = vec!["one".into()];

    let history_only = [
        (crate::metadata_write_policy::PRESET_KEY, "custom"),
        (crate::metadata_write_policy::MODE_NON_C2PA_KEY, "historyOnly"),
    ];
    crate::metadata_write_policy::with_test_prefs(&history_only, || {
        write_metadata(&jpg, &meta, None).unwrap();
        meta.keywords.push("two".into());
        write_metadata(&jpg, &meta, None).unwrap();
        assert_eq!(std::fs::read(&jpg).unwrap(), original, "the image file must not change");
        // Write All leaves photos whose mode is Save History Only alone.
        let summary = crate::pending_metadata::write_all_pending(&[jpg.clone()], true);
        assert_eq!(summary.history_only, vec![jpg.clone()]);
    });

    let sidecar = meta_json(&jpg);
    assert_eq!(sidecar["pendingChanges"], true);
    assert_eq!(sidecar["sourceFile"], "IMG_2002.JPG");
    assert_eq!(sidecar["metadata"]["title"], "Saved to history");
    assert_eq!(sidecar["metadata"]["keywords"], serde_json::json!(["one", "two"]));
    let history = sidecar["history"].as_array().unwrap();
    assert!(history.iter().any(|e| e["fieldID"] == "title" && e["newValue"] == "Saved to history"));
    assert!(history.iter().any(|e| e["fieldID"] == "keywords" && e["newValue"] == r#"["one","two"]"#));
    assert_eq!(read_metadata(&jpg).metadata.headline, "Saved to history");
    assert_eq!(crate::pending_metadata::photos_with_pending(tmp.path()), vec![jpg.clone()]);

    // With the default preset, Write All Pending embeds it and clears the flag.
    let summary = crate::pending_metadata::write_all_pending(&[jpg.clone()], true);
    assert_eq!(summary.written, vec![jpg.clone()]);
    assert_eq!(read_metadata_unlocked(&jpg).metadata.headline, "Saved to history");
    assert_eq!(meta_json(&jpg)["pendingChanges"], false);
}

#[test]
fn write_to_file_and_sidecar_writes_both_and_unsupported_formats_say_so() {
    let tmp = TempDir::new("write_both");
    let jpg = tmp.join("IMG_2003.JPG");
    write_test_jpeg(&jpg);
    let mut meta = PhotoMetadata::default();
    meta.headline = "Both places".into();
    let both = [
        (crate::metadata_write_policy::PRESET_KEY, "custom"),
        (crate::metadata_write_policy::MODE_NON_C2PA_KEY, "writeToFileAndXMPSidecar"),
    ];
    crate::metadata_write_policy::with_test_prefs(&both, || {
        write_metadata(&jpg, &meta, None).unwrap();
    });
    assert_eq!(read_metadata_unlocked(&jpg).metadata.headline, "Both places");
    let sidecar = std::fs::read_to_string(sidecar_xmp_path(&jpg)).unwrap();
    assert!(sidecar.contains("Both places"));

    // No embedded writer for HEIC: an XMP sidecar, and the message says why.
    let heic = tmp.join("IMG_2004.HEIC");
    std::fs::write(&heic, b"synthetic heic placeholder").unwrap();
    let message = write_metadata(&heic, &meta, None).unwrap();
    assert!(message.contains("HEIC"), "{message}");
    assert!(std::fs::read_to_string(sidecar_xmp_path(&heic)).unwrap().contains("Both places"));

    // Sidecar mode leaves the JPEG itself alone.
    let jpg2 = tmp.join("IMG_2005.JPG");
    write_test_jpeg(&jpg2);
    let original = std::fs::read(&jpg2).unwrap();
    let sidecar_only = [
        (crate::metadata_write_policy::PRESET_KEY, "custom"),
        (crate::metadata_write_policy::MODE_NON_C2PA_KEY, "writeToXMPSidecar"),
    ];
    crate::metadata_write_policy::with_test_prefs(&sidecar_only, || {
        write_metadata(&jpg2, &meta, None).unwrap();
    });
    assert_eq!(std::fs::read(&jpg2).unwrap(), original);
    assert_eq!(read_metadata(&jpg2).metadata.headline, "Both places");
}

#[test]
fn history_only_develop_save_writes_develop_but_no_pending_record() {
    let tmp = TempDir::new("pending_develop_only");
    let jpg = tmp.join("IMG_2006.JPG");
    write_test_jpeg(&jpg);
    let meta = read_metadata(&jpg).metadata;
    let edits = EditSettings {
        exposure: 0.75,
        ..Default::default()
    };
    let history_only = [
        (crate::metadata_write_policy::PRESET_KEY, "custom"),
        (crate::metadata_write_policy::MODE_NON_C2PA_KEY, "historyOnly"),
    ];
    crate::metadata_write_policy::with_test_prefs(&history_only, || {
        write_metadata(&jpg, &meta, Some(&edits)).unwrap();
    });
    // Develop settings have no pending store, so they still reach the file.
    let after = read_metadata(&jpg);
    assert!((after.edits.unwrap().exposure - 0.75).abs() < 1e-6);
    assert!(!crate::metadata_sidecar::sidecar_path(&jpg).unwrap().exists());
}

// ---------------------------------------------------------------------------------------------
// D11: named develop versions in SwiftUI's version catalog
// ---------------------------------------------------------------------------------------------

const VERSION_CATALOG: &str =
    include_str!("../../tests/fixtures/swift_compat/develop_versions.versions.json");
const CATALOG_VERSION_ID: &str = "6A3F1B2C-9D4E-4F50-8A61-B7C8D9E0F1A2";

fn photo_sha(photo: &Path) -> String {
    crate::ingest::sha256_hex(&crate::ingest::sha256_file(photo).unwrap())
}

/// The fixture catalog, bound to `photo`'s current bytes.
fn install_catalog(photo: &Path, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
    let sha = photo_sha(photo);
    let mut catalog: serde_json::Value =
        serde_json::from_str(&VERSION_CATALOG.replace("SOURCE_SHA256", &sha)).unwrap();
    catalog["source"]["byteCount"] = std::fs::metadata(photo).unwrap().len().into();
    catalog["source"]["canonicalURL"] = crate::photo_versions::source_url(photo).into();
    edit(&mut catalog);
    let dir = photo.parent().unwrap().join(".photo_versions/catalogs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{sha}.versions.json"));
    std::fs::write(&path, crate::swift_codable::to_swift_json(&catalog, crate::swift_codable::SwiftJsonFormat::PRETTY_SORTED_UNESCAPED)).unwrap();
    path
}

/// The only catalog in the photo's folder.
fn only_catalog(photo: &Path) -> (PathBuf, serde_json::Value) {
    let dir = photo.parent().unwrap().join(".photo_versions/catalogs");
    let files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".versions.json"))
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    let value = serde_json::from_slice(&std::fs::read(&files[0]).unwrap()).unwrap();
    (files[0].clone(), value)
}

fn version_settings_of(v: &crate::edits::EditVersion) -> EditSettings {
    serde_json::from_str(&v.settings_json).unwrap()
}

/// A JPEG whose embedded XMP has `apa:VersionsJson`, as older Rust builds wrote it.
fn jpeg_with_legacy_versions(photo: &Path) -> EditSettings {
    write_test_jpeg(photo);
    let mut alt = EditSettings::default();
    alt.exposure = 0.4;
    alt.rotation_quarter_turns = 1;
    let mut edits = EditSettings::default();
    edits.exposure = 0.2;
    edits.versions.push(crate::edits::EditVersion {
        id: 1,
        name: "Rust alt".into(),
        settings_json: serde_json::to_string(&alt).unwrap(),
    });
    edits.default_version_id = Some(1);
    jpeg::write_jpeg_metadata(photo, &PhotoMetadata::default(), Some(&edits)).unwrap();
    assert!(embedded_xmp(photo).contains("VersionsJson"));
    alt
}

fn embedded_xmp(photo: &Path) -> String {
    let bytes = std::fs::read(photo).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    let start = text.find("<x:xmpmeta").expect("embedded XMP");
    let end = text[start..].find("</x:xmpmeta>").unwrap() + start;
    text[start..end].to_string()
}

#[test]
fn swiftui_named_versions_are_read_from_the_folder_catalog() {
    let tmp = TempDir::new("versions_read");
    let jpg = tmp.join("IMG_3001.JPG");
    write_test_jpeg(&jpg);
    install_catalog(&jpg, |_| {});

    let edits = read_metadata(&jpg).edits.expect("versions need settings to carry them");
    assert_eq!(edits.versions.len(), 1);
    let v = &edits.versions[0];
    assert_eq!(v.name, "Warm harbour");
    assert_eq!(v.id, crate::photo_versions::version_id_for_uuid(CATALOG_VERSION_ID));
    assert_eq!(edits.default_version_id, Some(v.id));
    let s = version_settings_of(v);
    assert!((s.exposure - 0.65).abs() < 1e-6, "{}", s.exposure);
    assert!(s.saturation > 0.0 && s.blacks < 0.0);
    // The photo's own develop settings are untouched identity values.
    let mut main = edits.clone();
    main.versions.clear();
    main.default_version_id = None;
    assert!(main.is_identity());
}

#[test]
fn a_new_rust_version_joins_the_catalog_and_follows_the_jpeg_rewrite() {
    let tmp = TempDir::new("versions_add");
    let jpg = tmp.join("IMG_3001.JPG");
    write_test_jpeg(&jpg);
    let old_catalog = install_catalog(&jpg, |_| {});
    let original: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&old_catalog).unwrap()).unwrap();

    let bundle = read_metadata(&jpg);
    let mut edits = bundle.edits.clone().unwrap();
    edits.exposure = 1.2;
    edits.rotation_quarter_turns = 1;
    let rust_id = edits.save_named_version("Rust crop".into());
    write_metadata(&jpg, &bundle.metadata, Some(&edits)).unwrap();

    // The embedded write changed the bytes: the catalog now carries the new hash.
    let (path, catalog) = only_catalog(&jpg);
    assert_ne!(path, old_catalog);
    let sha = photo_sha(&jpg);
    assert_eq!(path.file_name().unwrap().to_string_lossy(), format!("{sha}.versions.json"));
    assert_eq!(catalog["source"]["sha256"], sha);
    assert_eq!(catalog["source"]["byteCount"], std::fs::metadata(&jpg).unwrap().len());
    assert_eq!(catalog["createdAt"], "2026-10-02T08:15:00Z");
    assert_eq!(catalog["defaultVersionID"], CATALOG_VERSION_ID);

    let versions = catalog["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 2);
    // SwiftUI's version is exactly as it was (notes, SDR, Skin Tone included).
    assert_eq!(versions[0], original["versions"][0]);
    let added = &versions[1];
    assert_eq!(added["name"], "Rust crop");
    assert_eq!(added["createdByAppBuild"], "rust");
    assert_eq!(added["snapshot"]["settingsSchemaVersion"], 1);
    assert_eq!(added["snapshot"]["dependencyManifest"], serde_json::json!([]));
    assert_eq!(added["snapshot"]["settings"]["exposure2012"], 1.2);
    // Rotation has no CameraRawSettings key: it is in this app's companion file.
    let uuid = added["id"].as_str().unwrap();
    assert!(tmp.join(&format!(".photo_versions/rust/{uuid}.json")).is_file());
    assert!(!embedded_xmp(&jpg).contains("VersionsJson"));

    // Read back: both versions, the Rust one exactly as saved.
    let again = read_metadata(&jpg).edits.unwrap();
    assert_eq!(again.versions.len(), 2);
    let saved = edits.versions.iter().find(|v| v.id == rust_id).unwrap();
    let read = version_settings_of(&again.versions[1]);
    assert_eq!(read, version_settings_of(saved));
    assert_eq!(read.rotation_quarter_turns, 1);

    // Saving again before a re-read doesn't duplicate the new version.
    write_metadata(&jpg, &bundle.metadata, Some(&edits)).unwrap();
    assert_eq!(only_catalog(&jpg).1["versions"].as_array().unwrap().len(), 2);
}

#[test]
fn versions_json_from_an_older_rust_build_moves_into_a_new_catalog() {
    let tmp = TempDir::new("versions_migrate");
    let jpg = tmp.join("IMG_3002.JPG");
    let alt = jpeg_with_legacy_versions(&jpg);

    let bundle = read_metadata(&jpg);
    let edits = bundle.edits.clone().unwrap();
    assert_eq!(edits.versions.len(), 1);
    write_metadata(&jpg, &bundle.metadata, Some(&edits)).unwrap();

    assert!(!embedded_xmp(&jpg).contains("VersionsJson"));
    let (_, catalog) = only_catalog(&jpg);
    assert_eq!(catalog["source"]["sha256"], photo_sha(&jpg));
    assert_eq!(catalog["source"]["filenameAtCreation"], "IMG_3002.JPG");
    let versions = catalog["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0]["name"], "Rust alt");
    assert_eq!(catalog["defaultVersionID"], versions[0]["id"]);

    let again = read_metadata(&jpg).edits.unwrap();
    assert_eq!(again.versions.len(), 1, "{:?}", again.versions);
    assert_eq!(version_settings_of(&again.versions[0]), alt);
    assert_eq!(again.default_version_id, Some(again.versions[0].id));
}

#[test]
fn a_newer_schema_catalog_is_left_alone_and_versions_stay_in_the_xmp() {
    let tmp = TempDir::new("versions_newer");
    let jpg = tmp.join("IMG_3003.JPG");
    jpeg_with_legacy_versions(&jpg);
    let newer = install_catalog(&jpg, |c| c["schemaVersion"] = 2.into());
    let before = std::fs::read(&newer).unwrap();

    let bundle = read_metadata(&jpg);
    let edits = bundle.edits.clone().unwrap();
    assert_eq!(edits.versions.len(), 1);
    assert_eq!(edits.versions[0].name, "Rust alt");
    let mut meta = bundle.metadata.clone();
    meta.headline = "Harbour".into();
    write_metadata(&jpg, &meta, Some(&edits)).unwrap();

    assert_eq!(std::fs::read(&newer).unwrap(), before);
    assert!(embedded_xmp(&jpg).contains("VersionsJson"));
}

#[test]
fn deleting_a_version_here_keeps_one_swiftui_added_after_the_read() {
    let tmp = TempDir::new("versions_delete");
    let jpg = tmp.join("IMG_3004.JPG");
    write_test_jpeg(&jpg);
    let path = install_catalog(&jpg, |_| {});

    let bundle = read_metadata(&jpg);
    let mut edits = bundle.edits.clone().unwrap();
    assert_eq!(edits.versions.len(), 1);

    // SwiftUI adds a version meanwhile.
    let mut catalog: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut added = catalog["versions"][0].clone();
    added["id"] = "0C1D2E3F-4A5B-4C6D-8E7F-8091A2B3C4D5".into();
    added["name"] = "Cool".into();
    added["createdAt"] = "2026-10-02T08:30:00Z".into();
    added["updatedAt"] = "2026-10-02T08:30:00Z".into();
    catalog["versions"].as_array_mut().unwrap().push(added);
    catalog["updatedAt"] = "2026-10-02T08:30:00Z".into();
    std::fs::write(&path, crate::swift_codable::to_swift_json(&catalog, crate::swift_codable::SwiftJsonFormat::PRETTY_SORTED_UNESCAPED)).unwrap();

    edits.versions.clear();
    edits.default_version_id = None;
    write_metadata(&jpg, &bundle.metadata, Some(&edits)).unwrap();

    let (_, catalog) = only_catalog(&jpg);
    let versions = catalog["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0]["name"], "Cool");
    assert!(catalog.get("defaultVersionID").is_none(), "{catalog}");
}

// ---------------------------------------------------------------------------------------------
// Orientation: SwiftUI rotates by rewriting the sidecar's `tiff:Orientation`
// ---------------------------------------------------------------------------------------------

const ROTATED_SIDECAR: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
 <rdf:Description rdf:about=""
   xmlns:tiff="http://ns.adobe.com/tiff/1.0/"
   xmlns:exif="http://ns.adobe.com/exif/1.0/"
   xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
   tiff:Orientation="6"
   exif:Orientation="6"
   photoshop:Headline="Rotated in SwiftUI"/>
</rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

fn attr_count(xml: &str, attr: &str) -> usize {
    xml.matches(&format!("{attr}=")).count()
}

#[test]
fn a_swiftui_rotation_shows_here_and_a_turn_here_is_written_the_swiftui_way() {
    let tmp = TempDir::new("orientation");
    let jpg = tmp.join("R.jpg");
    write_test_jpeg(&jpg); // 16×12, EXIF orientation 1
    let sidecar = tmp.join("R.xmp");
    std::fs::write(&sidecar, ROTATED_SIDECAR).unwrap();

    // Rotated only in SwiftUI (no develop): shown a quarter turn clockwise here.
    let bundle = read_metadata(&jpg);
    let e = bundle.edits.clone().expect("orientation-only edits");
    assert_eq!((e.rotation_quarter_turns, e.flip_horizontal, e.flip_vertical), (1, false, false));

    // A descriptive save writes no develop and leaves SwiftUI's orientation alone.
    let mut meta = bundle.metadata.clone();
    meta.headline = "Harbour".into();
    write_metadata(&jpg, &meta, Some(&e)).unwrap();
    let out = std::fs::read_to_string(&sidecar).unwrap();
    assert!(out.contains("tiff:Orientation=\"6\""), "{out}");
    assert!(!out.contains("RotationQuarterTurns"), "{out}");

    // Another turn and a flip here: the sidecar gets the composed orientation, once.
    let bundle = read_metadata(&jpg);
    let mut e = bundle.edits.clone().unwrap();
    e.rotation_quarter_turns = 2;
    e.flip_horizontal = true;
    write_metadata(&jpg, &bundle.metadata, Some(&e)).unwrap();
    let out = std::fs::read_to_string(&sidecar).unwrap();
    let expected = crate::exif_orientation::compose(1, 2, true, false);
    assert_eq!(expected, 4);
    assert!(out.contains("tiff:Orientation=\"4\"") && out.contains("exif:Orientation=\"4\""), "{out}");
    assert_eq!(attr_count(&out, "tiff:Orientation"), 1, "{out}");
    assert_eq!(attr_count(&out, "exif:Orientation"), 1, "{out}");
    // The photo's own XMP keeps no orientation: its EXIF isn't rewritten, so they'd disagree.
    let embedded = String::from_utf8_lossy(&std::fs::read(&jpg).unwrap()).into_owned();
    assert!(!embedded.contains("tiff:Orientation"));
    let back = read_metadata(&jpg).edits.unwrap();
    assert_eq!(crate::exif_orientation::compose(1, back.rotation_quarter_turns, back.flip_horizontal, back.flip_vertical), 4);

    // SwiftUI rotates again after the Rust save: its orientation wins over `apa:` turns.
    let swift = out.replace("tiff:Orientation=\"4\"", "tiff:Orientation=\"8\"");
    std::fs::write(&sidecar, swift).unwrap();
    let back = read_metadata(&jpg).edits.unwrap();
    assert_eq!((back.rotation_quarter_turns, back.flip_horizontal, back.flip_vertical), (3, false, false));
}

/// Read-only check against real photos: `APA_ORIENT_LIST` names a file listing photo paths that
/// have sidecars. Prints the file and sidecar orientation and the turns read; never writes.
#[test]
#[ignore]
fn real_sidecar_orientation_if_env_provided() {
    let Ok(list) = std::env::var("APA_ORIENT_LIST") else {
        return;
    };
    for line in std::fs::read_to_string(list).unwrap().lines().filter(|l| !l.trim().is_empty()) {
        let photo = Path::new(line.trim());
        let bundle = read_metadata(photo);
        let sidecar = [sidecar_xmp_path(photo), alt_sidecar_xmp_path(photo)]
            .into_iter()
            .find(|p| p.exists())
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|x| xmp::parse_xmp(&x).orientation);
        let (turns, fh, fv) = bundle
            .edits
            .as_ref()
            .map(|e| (e.rotation_quarter_turns, e.flip_horizontal, e.flip_vertical))
            .unwrap_or_default();
        println!(
            "{}: file {} sidecar {:?} -> turns {turns} flipH {fh} flipV {fv}",
            photo.file_name().unwrap().to_string_lossy(),
            bundle.technical.orientation,
            sidecar
        );
    }
}

/// Read-only: `APA_RAW_LIST` lists RAW files; the EXIF orientation this app reads must match
/// the one the decoder applies, or a sidecar orientation would be adopted on the wrong base.
#[test]
#[ignore]
fn raw_orientation_matches_the_decoder_if_env_provided() {
    let Ok(list) = std::env::var("APA_RAW_LIST") else {
        return;
    };
    let mut mismatches = Vec::new();
    for line in std::fs::read_to_string(list).unwrap().lines().filter(|l| !l.trim().is_empty()) {
        let path = Path::new(line.trim());
        let technical = read_metadata(path).technical.orientation;
        let Ok(source) = rawler::rawsource::RawSource::new(path) else { continue };
        let Ok(decoder) = rawler::get_decoder(&source) else { continue };
        let params = rawler::decoders::RawDecodeParams::default();
        let Ok(image) = decoder.raw_image(&source, &params, false) else {
            continue;
        };
        let md = decoder.raw_metadata(&source, &params).ok();
        // What the decoder actually applies (rawler's own value, or EXIF when rawler says 1).
        let decoded = crate::decoder::raw_pixel_orientation(image.orientation, md.as_ref()).to_u16();
        if technical.max(1) != decoded {
            mismatches.push(format!("{}: exif {technical} decoder {decoded}", path.display()));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

// ---------------------------------------------------------------------------------------------
// Sidecar precedence (SwiftUI `EffectiveMetadataResolver` + `SidecarReconciliation`)
// ---------------------------------------------------------------------------------------------

const SIDECAR_ONLY: &[(&str, &str)] = &[
    ("metadataWritePreset", "custom"),
    ("metadataWriteModeNonC2PA", "writeToXMPSidecar"),
];

fn sidecar_packet(attrs: &str) -> String {
    format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    {attrs}/>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#
    )
}

/// A JPEG whose embedded XMP/IIM carry a creator, copyright, date and headline, plus EXIF GPS.
fn jpeg_with_embedded_record(path: &Path) {
    write_test_jpeg(path);
    let embedded = PhotoMetadata {
        headline: "Embedded headline".into(),
        creators: vec!["Embedded Artist".into()],
        copyright: "© Embedded".into(),
        date_created: Some("2026-01-02T03:04:05".into()),
        ..Default::default()
    };
    jpeg::write_jpeg_metadata(path, &embedded, None).unwrap();
}

fn set_mtime(path: &Path, when: std::time::SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(when)
        .unwrap();
}

#[test]
fn a_descriptive_sidecar_replaces_the_embedded_record_and_saves_add_nothing() {
    let tmp = TempDir::new("sidecar_record");
    let jpg = tmp.join("IMG_1.JPG");
    let xmp = tmp.join("IMG_1.xmp");
    jpeg_with_embedded_record(&jpg);
    std::fs::write(&xmp, sidecar_packet(r#"photoshop:Headline="Sidecar headline""#)).unwrap();
    let now = std::time::SystemTime::now();
    set_mtime(&jpg, now - std::time::Duration::from_secs(60));
    set_mtime(&xmp, now);

    let read = read_metadata(&jpg).metadata;
    assert_eq!(read.headline, "Sidecar headline");
    assert!(read.creators.is_empty(), "embedded creator must not show through");
    assert_eq!(read.copyright, "");
    assert_eq!(read.date_created, None);

    crate::metadata_write_policy::with_test_prefs(SIDECAR_ONLY, || {
        write_metadata(&jpg, &read, None).unwrap();
    });
    let saved = std::fs::read_to_string(&xmp).unwrap();
    assert!(saved.contains("Sidecar headline"));
    for copied in ["dc:creator", "Embedded Artist", "photoshop:DateCreated", "dc:rights"] {
        assert!(!saved.contains(copied), "{copied} copied into the sidecar:\n{saved}");
    }
}

#[test]
fn a_sidecar_older_than_a_differing_photo_is_stale() {
    let tmp = TempDir::new("sidecar_stale");
    let jpg = tmp.join("IMG_2.JPG");
    let xmp = tmp.join("IMG_2.xmp");
    jpeg_with_embedded_record(&jpg);
    std::fs::write(&xmp, sidecar_packet(r#"photoshop:Headline="Old sidecar headline""#)).unwrap();
    let now = std::time::SystemTime::now();
    set_mtime(&xmp, now - std::time::Duration::from_secs(60));
    set_mtime(&jpg, now);

    // An external tool edited the photo after the sidecar was written: the photo wins.
    let read = read_metadata(&jpg).metadata;
    assert_eq!(read.headline, "Embedded headline");
    assert_eq!(read.creators, vec!["Embedded Artist".to_string()]);

    // Not when they agree (a copy or sync that only touched the date): the sidecar stays master,
    // so its rating applies.
    let agreeing = PhotoMetadata {
        rating: 4,
        ..read.clone()
    };
    std::fs::write(&xmp, xmp::serialize_xmp(&agreeing, None)).unwrap();
    set_mtime(&xmp, now - std::time::Duration::from_secs(60));
    set_mtime(&jpg, now);
    let read = read_metadata(&jpg).metadata;
    assert_eq!(read.headline, "Embedded headline");
    assert_eq!(read.rating, 4);
}

#[test]
fn a_develop_only_save_keeps_the_sidecar_record_but_an_edit_writes_it_in_full() {
    let tmp = TempDir::new("sidecar_develop_only");
    let jpg = tmp.join("IMG_3.JPG");
    let xmp = tmp.join("IMG_3.xmp");
    jpeg_with_embedded_record(&jpg);
    std::fs::write(&xmp, sidecar_packet(
        r#"crs:Version="17.0" crs:ProcessVersion="15.4" crs:Exposure2012="+0.50""#,
    ))
    .unwrap();

    // A develop-only sidecar is not a record: embedded values show through.
    let bundle = read_metadata(&jpg);
    assert_eq!(bundle.metadata.headline, "Embedded headline");
    assert_eq!(bundle.metadata.creators, vec!["Embedded Artist".to_string()]);
    let mut edits = bundle.edits.clone().expect("develop settings");
    assert!((edits.exposure - 0.5).abs() < 1e-6);

    // A develop save rewrites only the develop block (SwiftUI writes crs only).
    edits.exposure = 0.75;
    crate::metadata_write_policy::with_test_prefs(SIDECAR_ONLY, || {
        write_metadata(&jpg, &bundle.metadata, Some(&edits)).unwrap();
    });
    let saved = std::fs::read_to_string(&xmp).unwrap();
    assert!(saved.contains("0.75"), "{saved}");
    for copied in ["Embedded headline", "Embedded Artist", "photoshop:DateCreated", "dc:rights"] {
        assert!(!saved.contains(copied), "{copied} copied into the sidecar:\n{saved}");
    }

    // A descriptive save writes the whole record, as SwiftUI's `saveSidecar` does.
    let mut meta = read_metadata(&jpg).metadata;
    meta.headline = "Captioned".into();
    crate::metadata_write_policy::with_test_prefs(SIDECAR_ONLY, || {
        write_metadata(&jpg, &meta, Some(&edits)).unwrap();
    });
    let saved = std::fs::read_to_string(&xmp).unwrap();
    assert!(saved.contains("Captioned"));
    assert!(saved.contains("Embedded Artist"));
    assert!(saved.contains("0.75"));
}

#[test]
fn readers_use_only_swiftuis_exif_fallbacks() {
    let tmp = TempDir::new("exif_fallbacks");
    let jpg = tmp.join("IMG_4.JPG");
    write_test_jpeg(&jpg);
    let tech = TechnicalMeta {
        captured: Some("2026-03-04 05:06:07".into()),
        gps_latitude: Some(59.9),
        gps_longitude: Some(10.7),
        gps_altitude: Some(12.5),
        ..Default::default()
    };
    let exif_meta = PhotoMetadata {
        description: "OLYMPUS DIGITAL CAMERA".into(),
        creators: vec!["Exif Artist".into()],
        copyright: "© Exif".into(),
        ..Default::default()
    };
    let app1 = exif::build_exif_app1(&tech, Some(&exif_meta), 1);
    let bytes = std::fs::read(&jpg).unwrap();
    let mut out = bytes[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&app1);
    out.extend_from_slice(&bytes[2..]);
    std::fs::write(&jpg, out).unwrap();

    let bundle = read_metadata(&jpg);
    assert!(bundle.technical.captured.is_some());
    assert_eq!(bundle.metadata.date_created, None, "capture date is not Date Created");
    assert_eq!(bundle.metadata.description, "", "EXIF ImageDescription isn't read");
    assert_eq!(bundle.metadata.gps_altitude, None, "altitude stays technical");
    assert_eq!(bundle.metadata.creators, vec!["Exif Artist".to_string()]);
    assert_eq!(bundle.metadata.copyright, "© Exif");
    assert!(bundle.metadata.gps_latitude.is_some());
}

#[test]
fn a_create_date_standing_in_for_date_created_is_not_copied() {
    let packet = |attrs: &str| {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
 xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" {attrs}/></rdf:RDF></x:xmpmeta>"#
        )
    };
    let original = packet(r#"xmp:CreateDate="2024-04-04T18:18:00""#);
    let meta = xmp::parse_xmp(&original).metadata;
    assert_eq!(meta.date_created.as_deref(), Some("2024-04-04T18:18:00"));
    let out = xmp::serialize_xmp_preserving(Some(&original), &meta, None);
    assert!(!out.contains("photoshop:DateCreated"), "{out}");
    assert!(out.contains(r#"xmp:CreateDate="2024-04-04T18:18:00""#));
    assert_eq!(xmp::parse_xmp(&out).metadata.date_created, meta.date_created);

    // An edited date is written as Date Created.
    let mut edited = meta.clone();
    edited.date_created = Some("2024-04-05T09:00:00".into());
    let out = xmp::serialize_xmp_preserving(Some(&original), &edited, None);
    assert!(out.contains(r#"photoshop:DateCreated="2024-04-05T09:00:00""#), "{out}");
}
