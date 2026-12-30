//! Per-photo scan signatures stored in `face_data.json` → `scannedFiles`.
//!
//! Port of SwiftUI `FileSignature` + `FaceScanContentFingerprint`
//! (`Models/FaceData.swift`, `Services/FaceDataStorageService.swift`). Writing the same
//! `modificationDate` / `fileSize` / `contentFingerprint` values lets the SwiftUI app treat
//! photos scanned by this app as current (and vice versa), so neither app needlessly rescans
//! after the other's metadata-only writes.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const SAMPLE_SIZE: u64 = 64 * 1024;
const MAXIMUM_HEADER_BYTES: u64 = 16 * 1024 * 1024;
const MAXIMUM_SEGMENTS: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub struct FileSignature {
    /// Foundation reference-date seconds (`Date`), computed exactly like CoreFoundation does
    /// from the file's `timespec`, so equality comparisons with SwiftUI-written values hold.
    pub modification_date: f64,
    pub file_size: i64,
    pub content_fingerprint: Option<String>,
}

impl FileSignature {
    pub fn has_same_file_facts(&self, other: &FileSignature) -> bool {
        self.modification_date == other.modification_date && self.file_size == other.file_size
    }

    /// `FileSignature.storedFacesAreCurrent`.
    pub fn stored_faces_are_current(stored: Option<&FileSignature>, current: Option<&FileSignature>) -> bool {
        let (Some(stored), Some(current)) = (stored, current) else {
            return false;
        };
        if stored.has_same_file_facts(current) {
            return true;
        }
        match (&stored.content_fingerprint, &current.content_fingerprint) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut m = serde_json::Map::new();
        if let Some(fp) = &self.content_fingerprint {
            m.insert("contentFingerprint".into(), fp.clone().into());
        }
        m.insert("fileSize".into(), self.file_size.into());
        m.insert("modificationDate".into(), json_date(self.modification_date));
        serde_json::Value::Object(m)
    }

    pub fn from_json(v: &serde_json::Value) -> Option<Self> {
        Some(Self {
            modification_date: v.get("modificationDate")?.as_f64()?,
            file_size: v.get("fileSize")?.as_i64()?,
            content_fingerprint: v
                .get("contentFingerprint")
                .and_then(|f| f.as_str())
                .map(str::to_string),
        })
    }
}

/// Dates that are whole seconds are written as integers, like Foundation's encoder does.
pub fn json_date(t: f64) -> serde_json::Value {
    if t.fract() == 0.0 && t.abs() < 9.0e15 {
        serde_json::Value::from(t as i64)
    } else {
        serde_json::Value::from(t)
    }
}

/// Date/size facts for `path` (no content read).
pub fn read_file_facts(path: &Path) -> Option<FileSignature> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let d = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    // CoreFoundation: (tv_sec - kCFAbsoluteTimeIntervalSince1970) + 1e-9 * tv_nsec
    let modification_date = (d.as_secs() as f64 - crate::swift_codec::APPLE_REFERENCE_UNIX_OFFSET)
        + 1.0e-9 * d.subsec_nanos() as f64;
    Some(FileSignature {
        modification_date,
        file_size: meta.len() as i64,
        content_fingerprint: None,
    })
}

/// Full signature (facts + JPEG content fingerprint) as SwiftUI records after a scan.
pub fn read_signature(path: &Path) -> Option<FileSignature> {
    let mut sig = read_file_facts(path)?;
    sig.content_fingerprint = content_fingerprint(path);
    Some(sig)
}

/// `FaceScanContentFingerprint.compute`: JPEG only, `jpeg-v2:<sha256 hex>`.
pub fn content_fingerprint(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    if !matches!(ext.as_str(), "jpg" | "jpeg" | "jpe") {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let file_size = file.seek(SeekFrom::End(0)).ok()?;
    let mut read = |offset: u64, count: u64| -> Option<Vec<u8>> {
        if offset.checked_add(count)? > file_size {
            return None;
        }
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0u8; count as usize];
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    compute_fingerprint(file_size, &mut read)
}

fn compute_fingerprint(
    file_size: u64,
    read: &mut dyn FnMut(u64, u64) -> Option<Vec<u8>>,
) -> Option<String> {
    if file_size <= 4 {
        return None;
    }
    let soi = read(0, 2)?;
    if soi[0] != 0xFF || soi[1] != 0xD8 {
        return None;
    }
    let mut hasher = Sha256::new();
    let mut offset: u64 = 2;
    let mut saw_frame = false;
    let mut orientation: Option<i64> = None;
    let mut segments = 0usize;
    while offset + 4 <= file_size && offset <= MAXIMUM_HEADER_BYTES && segments < MAXIMUM_SEGMENTS {
        segments += 1;
        let head = read(offset, 2)?;
        if head[0] != 0xFF {
            return None;
        }
        let marker = head[1];
        if marker == 0xFF {
            offset += 1;
            continue;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            offset += 2;
            continue;
        }
        if marker == 0xD9 {
            return None;
        }
        let length_bytes = read(offset + 2, 2)?;
        let length = ((length_bytes[0] as u64) << 8) | length_bytes[1] as u64;
        let segment_end = offset + 2 + length;
        if length < 2 || segment_end > file_size {
            return None;
        }
        if marker == 0xDA {
            if !saw_frame {
                return None;
            }
            let scan_length = file_size - offset;
            hasher.update(scan_length.to_be_bytes());
            let sample_length = SAMPLE_SIZE.min(scan_length);
            let middle = offset + (scan_length - sample_length) / 2;
            for start in [offset, middle, file_size - sample_length] {
                let sample = read(start, sample_length)?;
                hasher.update(&sample);
            }
            hasher.update(orientation.unwrap_or(1).to_be_bytes());
            let digest = hasher.finalize();
            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            return Some(format!("jpeg-v2:{hex}"));
        }
        if marker == 0xE1 && orientation.is_none() && length > 8 {
            if let Some(payload) = read(offset + 4, length - 2) {
                orientation = exif_orientation(&payload);
            }
        }
        let is_metadata = (0xE0..=0xEF).contains(&marker) || marker == 0xFE;
        if !is_metadata {
            if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
                saw_frame = true;
            }
            let segment = read(offset, 2 + length)?;
            hasher.update(&segment);
        }
        offset = segment_end;
    }
    None
}

/// IFD0 tag 0x0112 from an APP1 "Exif\0\0" payload.
fn exif_orientation(payload: &[u8]) -> Option<i64> {
    if payload.len() < 14 || payload[0..6] != [0x45, 0x78, 0x69, 0x66, 0, 0] {
        return None;
    }
    let tiff = &payload[6..];
    let little = match (tiff[0], tiff[1]) {
        (0x49, 0x49) => true,
        (0x4D, 0x4D) => false,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<i64> {
        if at + 2 > tiff.len() {
            return None;
        }
        Some(if little {
            tiff[at] as i64 | (tiff[at + 1] as i64) << 8
        } else {
            (tiff[at] as i64) << 8 | tiff[at + 1] as i64
        })
    };
    let u32_at = |at: usize| -> Option<i64> {
        let high = u16_at(if little { at + 2 } else { at })?;
        let low = u16_at(if little { at } else { at + 2 })?;
        Some(high << 16 | low)
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)?;
    if count >= 1000 {
        return None;
    }
    for index in 0..count as usize {
        let entry = ifd + 2 + index * 12;
        let tag = u16_at(entry)?;
        if tag == 0x0112 {
            return u16_at(entry + 8);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_jpeg(app1: &[u8]) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        if !app1.is_empty() {
            v.extend_from_slice(&[0xFF, 0xE1]);
            v.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
            v.extend_from_slice(app1);
        }
        // SOF0 with a minimal body
        v.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 8, 0, 1, 0, 1, 1, 1, 0x11, 0]);
        // SOS
        v.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 1, 1, 0, 0, 0x3F, 0]);
        v.extend_from_slice(&[0x12, 0x34, 0x56, 0xFF, 0xD9]);
        v
    }

    fn fp(bytes: &[u8]) -> Option<String> {
        let data = bytes.to_vec();
        let mut read = |o: u64, c: u64| -> Option<Vec<u8>> {
            let end = o.checked_add(c)? as usize;
            data.get(o as usize..end).map(|s| s.to_vec())
        };
        compute_fingerprint(data.len() as u64, &mut read)
    }

    #[test]
    fn metadata_segments_do_not_change_the_fingerprint() {
        let plain = fp(&tiny_jpeg(&[])).unwrap();
        assert!(plain.starts_with("jpeg-v2:"));
        let xmp = fp(&tiny_jpeg(b"http://ns.adobe.com/xap/1.0/\0<x/>")).unwrap();
        assert_eq!(plain, xmp);
        // An EXIF orientation of 6 changes the face geometry, so it changes the print.
        let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
        exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        let rotated = fp(&tiny_jpeg(&exif)).unwrap();
        assert_ne!(plain, rotated);
        assert!(fp(b"not a jpeg").is_none());
    }

    #[test]
    fn current_rule_matches_swift() {
        let a = FileSignature { modification_date: 1.0, file_size: 10, content_fingerprint: Some("x".into()) };
        let mut b = a.clone();
        b.modification_date = 2.0;
        assert!(FileSignature::stored_faces_are_current(Some(&a), Some(&b)));
        b.content_fingerprint = None;
        assert!(!FileSignature::stored_faces_are_current(Some(&a), Some(&b)));
        assert!(!FileSignature::stored_faces_are_current(None, Some(&b)));
    }

    /// Manual check against a real SwiftUI-scanned photo (read-only):
    /// `FACE_FP_SAMPLE=/path/photo.jpg FACE_FP_EXPECTED=jpeg-v2:… cargo test fingerprint_matches_swift -- --ignored`
    #[test]
    #[ignore]
    fn fingerprint_matches_swift_sample() {
        let path = std::env::var("FACE_FP_SAMPLE").expect("FACE_FP_SAMPLE");
        let expected = std::env::var("FACE_FP_EXPECTED").expect("FACE_FP_EXPECTED");
        assert_eq!(content_fingerprint(Path::new(&path)).as_deref(), Some(expected.as_str()));
    }
}
