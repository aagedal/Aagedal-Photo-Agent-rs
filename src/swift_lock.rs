//! SwiftUI's cross-process folder reservation (`MCPProcessReservation.acquireFolder`) plus the
//! SHA-256 it keys lock files with.
//!
//! SwiftUI's app and its MCP helper serialize writes to a folder's shared files (team library
//! directory, `.face_data/face_data.json`) with a non-blocking exclusive `flock` on
//! `<per-user Darwin temp dir>/aagedal-photo-agent-reservations-<uid>/<sha256hex(key)>.lock`,
//! where `key = "folder:" + NFC-lowercased realpath(folder)`. Taking the same lock here keeps the
//! Rust app, the Rust MCP binary and the SwiftUI app from interleaving writes.
//!
//! Depends only on std (and CoreFoundation on macOS), so the MCP binary can include it.

use std::fs::File;
use std::path::{Path, PathBuf};

/// Why a reservation could not be taken (SwiftUI `MCPProcessReservationError`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationError {
    Busy,
    Unavailable,
}

impl std::fmt::Display for ReservationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ReservationError::Busy => {
                "This photo or folder is busy with another task, such as a face scan or rename. Try again when it finishes."
            }
            ReservationError::Unavailable => {
                "Photo Agent couldn't prepare this folder for changes. Try again."
            }
        })
    }
}

impl std::error::Error for ReservationError {}

/// A held folder reservation; dropping it unlocks and closes the lock file.
#[derive(Debug)]
pub struct FolderReservation {
    #[allow(dead_code)]
    file: Option<File>,
}

/// Take SwiftUI's exclusive folder reservation without waiting.
pub fn acquire_folder(folder: &Path) -> Result<FolderReservation, ReservationError> {
    let key = format!("folder:{}", normalize_key_component(&canonical_path(folder)?));
    acquire(&key)
}

/// Take the reservation, retrying while another process holds it, for up to `timeout`.
pub fn acquire_folder_waiting(
    folder: &Path,
    timeout: std::time::Duration,
) -> Result<FolderReservation, ReservationError> {
    let start = std::time::Instant::now();
    loop {
        match acquire_folder(folder) {
            Err(ReservationError::Busy) if start.elapsed() < timeout => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

/// SwiftUI `canonicalManagedListPath`: realpath of the nearest existing ancestor with the
/// missing suffix re-appended, trailing slashes removed.
pub fn canonical_path(path: &Path) -> Result<String, ReservationError> {
    let raw = path.to_str().ok_or(ReservationError::Unavailable)?;
    if !path.is_absolute() || raw.contains('\0') {
        return Err(ReservationError::Unavailable);
    }
    let mut ancestor = raw.to_string();
    while ancestor.len() > 1 && ancestor.ends_with('/') {
        ancestor.pop();
    }
    let mut suffix: Vec<String> = Vec::new();
    loop {
        match std::fs::canonicalize(&ancestor) {
            Ok(resolved) => {
                let mut canonical = resolved.to_str().ok_or(ReservationError::Unavailable)?.to_string();
                for component in suffix.iter().rev() {
                    if canonical != "/" {
                        canonical.push('/');
                    }
                    canonical.push_str(component);
                }
                return Ok(canonical);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && ancestor != "/" => {
                let slash = ancestor.rfind('/').ok_or(ReservationError::Unavailable)?;
                suffix.push(ancestor[slash + 1..].to_string());
                ancestor = if slash == 0 { "/".to_string() } else { ancestor[..slash].to_string() };
            }
            Err(_) => return Err(ReservationError::Unavailable),
        }
    }
}

/// `precomposedStringWithCanonicalMapping.lowercased(with: en_US_POSIX)`. Exact on macOS via
/// CoreFoundation; elsewhere only lowercased (paths there are rarely decomposed).
pub fn normalize_key_component(path: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        if let Some(s) = cf_nfc_lowercase(path) {
            return s;
        }
    }
    path.to_lowercase()
}

#[cfg(target_os = "macos")]
fn cf_nfc_lowercase(s: &str) -> Option<String> {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use core_foundation_sys::locale::CFLocaleCreate;
    use core_foundation_sys::string::{
        CFStringCreateMutableCopy, CFStringLowercase, CFStringNormalize,
        kCFStringNormalizationFormC,
    };
    unsafe {
        let source = CFString::new(s);
        let mutable = CFStringCreateMutableCopy(std::ptr::null(), 0, source.as_concrete_TypeRef());
        if mutable.is_null() {
            return None;
        }
        CFStringNormalize(mutable, kCFStringNormalizationFormC);
        let locale_id = CFString::new("en_US_POSIX");
        let locale = CFLocaleCreate(std::ptr::null(), locale_id.as_concrete_TypeRef());
        CFStringLowercase(mutable, locale);
        if !locale.is_null() {
            core_foundation_sys::base::CFRelease(locale as _);
        }
        let result = CFString::wrap_under_create_rule(mutable as _);
        Some(result.to_string())
    }
}

#[cfg(unix)]
mod sys {
    use std::os::raw::{c_char, c_int};

    pub const LOCK_EX: c_int = 2;
    pub const LOCK_NB: c_int = 4;

    unsafe extern "C" {
        pub fn flock(fd: c_int, operation: c_int) -> c_int;
        pub fn getuid() -> u32;
        #[cfg(target_os = "macos")]
        pub fn confstr(name: c_int, buf: *mut c_char, len: usize) -> usize;
    }

    #[cfg(target_os = "macos")]
    pub const CS_DARWIN_USER_TEMP_DIR: c_int = 65537;
    #[allow(dead_code)]
    pub type CChar = c_char;
}

/// `<realpath(_CS_DARWIN_USER_TEMP_DIR)>/aagedal-photo-agent-reservations-<uid>`.
#[cfg(unix)]
pub fn reservations_dir() -> PathBuf {
    #[allow(unused_mut)]
    let mut base: Option<PathBuf> = None;
    #[cfg(target_os = "macos")]
    unsafe {
        let mut buf = vec![0 as sys::CChar; 1024];
        let written = sys::confstr(sys::CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr(), buf.len());
        if written > 1 && written <= buf.len() {
            let bytes: Vec<u8> = buf.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
            if let Ok(text) = String::from_utf8(bytes) {
                base = Some(PathBuf::from(text));
            }
        }
    }
    let base = base.unwrap_or_else(std::env::temp_dir);
    let base = std::fs::canonicalize(&base).unwrap_or(base);
    base.join(format!("aagedal-photo-agent-reservations-{}", unsafe { sys::getuid() }))
}

#[cfg(unix)]
fn acquire(key: &str) -> Result<FolderReservation, ReservationError> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::os::unix::io::AsRawFd;

    let root = reservations_dir();
    if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(&root)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(ReservationError::Unavailable);
    }
    let uid = unsafe { sys::getuid() };
    let meta = std::fs::symlink_metadata(&root).map_err(|_| ReservationError::Unavailable)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(ReservationError::Unavailable);
    }
    let digest: String = sha256(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    const O_NOFOLLOW: i32 = if cfg!(target_os = "macos") { 0x0100 } else { 0o400000 };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(root.join(format!("{digest}.lock")))
        .map_err(|_| ReservationError::Unavailable)?;
    let meta = file.metadata().map_err(|_| ReservationError::Unavailable)?;
    if !meta.is_file() || meta.uid() != uid || meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
        return Err(ReservationError::Unavailable);
    }
    if unsafe { sys::flock(file.as_raw_fd(), sys::LOCK_EX | sys::LOCK_NB) } != 0 {
        let err = std::io::Error::last_os_error();
        return Err(if err.kind() == std::io::ErrorKind::WouldBlock {
            ReservationError::Busy
        } else {
            ReservationError::Unavailable
        });
    }
    // Closing the descriptor on drop releases the flock.
    Ok(FolderReservation { file: Some(file) })
}

#[cfg(not(unix))]
fn acquire(_key: &str) -> Result<FolderReservation, ReservationError> {
    Ok(FolderReservation { file: None })
}

// -----------------------------------------------------------------------------
// Minimal SHA-256 (FIPS 180-4): lock keys and MCP team revisions; no crypto dependency.
// -----------------------------------------------------------------------------

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_path_resolves_existing_ancestor_and_keeps_missing_suffix() {
        let tmp = std::env::temp_dir().join(format!("apa_lock_canon_{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let real = std::fs::canonicalize(&tmp).unwrap();
        let missing = tmp.join("not").join("there/");
        assert_eq!(
            canonical_path(&missing).unwrap(),
            format!("{}/not/there", real.display())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn key_component_is_nfc_lowercased() {
        // "Ha\u{30a}ndball" (decomposed å) and "Håndball" share one key.
        assert_eq!(normalize_key_component("/X/Ha\u{30a}ndball"), "/x/h\u{e5}ndball");
    }

    #[cfg(unix)]
    #[test]
    fn second_reservation_of_same_folder_is_busy_until_released() {
        let tmp = std::env::temp_dir().join(format!("apa_lock_busy_{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let held = acquire_folder(&tmp).unwrap();
        assert_eq!(acquire_folder(&tmp).unwrap_err(), ReservationError::Busy);
        drop(held);
        assert!(acquire_folder(&tmp).is_ok());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
