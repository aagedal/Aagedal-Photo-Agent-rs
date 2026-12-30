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
