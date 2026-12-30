//! Cross-process write reservations, compatible with the SwiftUI app.
//!
//! This is a port of SwiftUI's `MCPProcessReservation` (Services/Automation/MCPServerCore.swift).
//! The SwiftUI app, its MCP helper, and this app all take the same `flock` on the same lock
//! files before writing shared files. That keeps them from interleaving writes to a photo's
//! XMP or sidecar, a folder's `.face_data/face_data.json`, `mission_context.json`, keyword
//! lists, and so on.
//!
//! The protocol:
//! - Directory: `<per-user temp dir>/aagedal-photo-agent-reservations-<uid>/`, mode 0700. On
//!   macOS the base is `confstr(_CS_DARWIN_USER_TEMP_DIR)` with symlinks resolved.
//! - Lock file: `<lowercase hex sha256 of key>.lock`, mode 0600, held with `flock(LOCK_NB)`.
//! - Keys:
//!   - `folder:<canonical folder path>`
//!   - `photo:<canonical path without extension>`, so RAW+JPEG pairs share one lock
//!   - `managed-keyword-list:<canonical path>`
//!   - `keyword-settings:<identifier>`
//!
//!   Paths are realpath-resolved (nearest existing ancestor plus the missing suffix),
//!   NFC-normalized and lowercased.
//! - [`acquire_photo`] takes `folder:` shared plus `photo:` exclusive. Folder-wide writers use
//!   [`acquire_folder`], which takes `folder:` exclusive.
//!
//! Locks are advisory and non-blocking. A busy lock returns [`ReservationError::Busy`];
//! callers that should wait use the `*_waiting` variants.
//!
//! This module depends on nothing else in the crate, so the standalone MCP binary can include
//! it with `#[path]`.

#![allow(dead_code)] // Foundation API; consumers land incrementally.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

/// Why a reservation could not be taken. The messages match SwiftUI's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationError {
    /// Another process (or this one) holds a conflicting lock.
    Busy,
    /// The lock directory or file could not be prepared, or the path is invalid.
    Unavailable,
}

impl std::fmt::Display for ReservationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReservationError::Busy => f.write_str(
                "This photo or folder is busy with another task, such as a face scan or rename. Try again when it finishes.",
            ),
            ReservationError::Unavailable => {
                f.write_str("Photo Agent couldn't prepare this folder for changes. Try again.")
            }
        }
    }
}

impl std::error::Error for ReservationError {}

/// Held locks. Dropping the lease releases them.
#[derive(Debug)]
pub struct ReservationLease {
    #[cfg(unix)]
    fds: Vec<std::os::fd::OwnedFd>,
    photo_key: Option<String>,
}

impl ReservationLease {
    /// True when this lease is a photo lease covering `photo` (any extension of the same stem).
    pub fn covers_photo(&self, photo: &Path) -> bool {
        self.photo_key.as_deref() == Some(normalized_photo_key(photo).as_str())
    }
}

#[cfg(unix)]
impl Drop for ReservationLease {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        for fd in self.fds.drain(..).rev() {
            // SAFETY: fd is a valid open descriptor owned by this lease. Closing also
            // releases the flock; the explicit unlock mirrors SwiftUI.
            unsafe {
                libc::flock(fd.as_raw_fd(), libc::LOCK_UN);
            }
            drop(fd);
        }
    }
}

/// Reserves one photo for writing: `folder:` shared and `photo:` exclusive.
pub fn acquire_photo(photo: &Path) -> Result<ReservationLease, ReservationError> {
    let canonical = canonical_path(photo)?;
    let folder = normalize_key_component(&parent_of(&canonical));
    let photo_key = normalize_key_component(&without_extension(&canonical));
    #[cfg(unix)]
    {
        let folder_fd = imp::acquire(&format!("folder:{folder}"), libc::LOCK_SH)?;
        let photo_fd = imp::acquire(&format!("photo:{photo_key}"), libc::LOCK_EX)?;
        Ok(ReservationLease {
            fds: vec![folder_fd, photo_fd],
            photo_key: Some(photo_key),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
        Ok(ReservationLease {
            photo_key: Some(photo_key),
        })
    }
}

/// Reserves a whole folder exclusively, for folder-wide files like `face_data.json`,
/// `match_roster.json`, `mission_context.json` and batch rename.
pub fn acquire_folder(folder: &Path) -> Result<ReservationLease, ReservationError> {
    let key = format!("folder:{}", normalize_key_component(&canonical_path(folder)?));
    exclusive(&key)
}

/// Reserves a managed keyword list file (Person Names, keyword lists, approved lists).
pub fn acquire_managed_list(list: &Path) -> Result<ReservationLease, ReservationError> {
    let key = format!(
        "managed-keyword-list:{}",
        normalize_key_component(&canonical_path(list)?)
    );
    exclusive(&key)
}

/// Reserves a keyword-settings namespace (SwiftUI uses a stable identifier per list kind).
pub fn acquire_keyword_settings(identifier: &str) -> Result<ReservationLease, ReservationError> {
    exclusive(&format!("keyword-settings:{identifier}"))
}

/// [`acquire_photo`], retrying while busy until `timeout`.
pub fn acquire_photo_waiting(
    photo: &Path,
    timeout: Duration,
) -> Result<ReservationLease, ReservationError> {
    retry(timeout, || acquire_photo(photo))
}

/// [`acquire_folder`], retrying while busy until `timeout`.
pub fn acquire_folder_waiting(
    folder: &Path,
    timeout: Duration,
) -> Result<ReservationLease, ReservationError> {
    retry(timeout, || acquire_folder(folder))
}

/// [`acquire_managed_list`], retrying while busy until `timeout`.
pub fn acquire_managed_list_waiting(
    list: &Path,
    timeout: Duration,
) -> Result<ReservationLease, ReservationError> {
    retry(timeout, || acquire_managed_list(list))
}

fn retry(
    timeout: Duration,
    mut attempt: impl FnMut() -> Result<ReservationLease, ReservationError>,
) -> Result<ReservationLease, ReservationError> {
    let deadline = Instant::now() + timeout;
    loop {
        match attempt() {
            Err(ReservationError::Busy) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(40));
            }
            other => return other,
        }
    }
}

fn exclusive(key: &str) -> Result<ReservationLease, ReservationError> {
    #[cfg(unix)]
    {
        Ok(ReservationLease {
            fds: vec![imp::acquire(key, libc::LOCK_EX)?],
            photo_key: None,
        })
    }
    #[cfg(not(unix))]
    {
        let _ = key;
        Ok(ReservationLease { photo_key: None })
    }
}

/// The photo key SwiftUI derives: canonical path without its extension, normalized.
pub fn normalized_photo_key(photo: &Path) -> String {
    let canonical = canonical_path(photo).unwrap_or_else(|_| photo.to_string_lossy().into_owned());
    normalize_key_component(&without_extension(&canonical))
}

/// SwiftUI's `canonicalManagedListPath`: realpath of the nearest existing ancestor, with the
/// missing suffix re-appended, so a file that doesn't exist yet and an existing alias of it
/// map to the same key. POSIX spelling is kept (`/private/var`, not `/var`).
pub fn canonical_path(path: &Path) -> Result<String, ReservationError> {
    let raw = path.to_str().ok_or(ReservationError::Unavailable)?;
    if !raw.starts_with('/') || raw.contains('\0') {
        return Err(ReservationError::Unavailable);
    }
    let mut ancestor = raw.trim_end_matches('/').to_string();
    if ancestor.is_empty() {
        ancestor = "/".to_string();
    }
    let mut suffix: Vec<String> = Vec::new();
    loop {
        match std::fs::canonicalize(&ancestor) {
            Ok(resolved) => {
                let mut canonical = resolved
                    .to_str()
                    .ok_or(ReservationError::Unavailable)?
                    .to_string();
                for component in suffix.iter().rev() {
                    if canonical != "/" {
                        canonical.push('/');
                    }
                    canonical.push_str(component);
                }
                return Ok(canonical);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound && ancestor != "/" => {
                let slash = ancestor.rfind('/').ok_or(ReservationError::Unavailable)?;
                suffix.push(ancestor[slash + 1..].to_string());
                ancestor = if slash == 0 {
                    "/".to_string()
                } else {
                    ancestor[..slash].to_string()
                };
            }
            Err(_) => return Err(ReservationError::Unavailable),
        }
    }
}

/// NFC (precomposed) then lowercase, like Swift's
/// `precomposedStringWithCanonicalMapping.lowercased(with: en_US_POSIX)`.
pub fn normalize_key_component(path: &str) -> String {
    nfc(path).to_lowercase()
}

/// `NSString.deletingLastPathComponent`.
fn parent_of(path: &str) -> String {
    match Path::new(path).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_string_lossy().into_owned(),
        _ => "/".to_string(),
    }
}

/// `NSString.deletingPathExtension`: drops the last `.ext` of the final component only.
fn without_extension(path: &str) -> String {
    let p = Path::new(path);
    match (p.file_stem(), p.extension()) {
        (Some(stem), Some(_)) => {
            let mut out = PathBuf::new();
            for component in p.parent().into_iter().flat_map(|parent| parent.components()) {
                if let Component::RootDir = component {
                    out.push("/");
                } else {
                    out.push(component.as_os_str());
                }
            }
            out.push(stem);
            out.to_string_lossy().into_owned()
        }
        _ => path.to_string(),
    }
}

#[cfg(target_os = "macos")]
fn nfc(s: &str) -> String {
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use core_foundation_sys::string::{
        CFStringCreateMutableCopy, CFStringNormalize, kCFStringNormalizationFormC,
    };
    if s.is_ascii() {
        return s.to_string();
    }
    let source = CFString::new(s);
    // SAFETY: CFStringCreateMutableCopy returns a new +1 mutable string, which we normalize in
    // place and then hand to wrap_under_create_rule (a CFMutableString is a CFString).
    unsafe {
        let mutable = CFStringCreateMutableCopy(std::ptr::null(), 0, source.as_concrete_TypeRef());
        if mutable.is_null() {
            return s.to_string();
        }
        CFStringNormalize(mutable, kCFStringNormalizationFormC);
        CFString::wrap_under_create_rule(mutable as _).to_string()
    }
}

#[cfg(not(target_os = "macos"))]
fn nfc(s: &str) -> String {
    // Off macOS only Rust processes take these locks, and they all use this same function.
    s.to_string()
}

#[cfg(unix)]
mod imp {
    use super::ReservationError;
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::MetadataExt;

    pub(super) fn reservation_dir() -> String {
        let base = user_temp_dir();
        let uid = unsafe { libc::getuid() };
        format!(
            "{}/aagedal-photo-agent-reservations-{uid}",
            base.trim_end_matches('/')
        )
    }

    #[cfg(target_os = "macos")]
    fn user_temp_dir() -> String {
        let mut buf = vec![0 as libc::c_char; libc::PATH_MAX as usize];
        // SAFETY: buf is writable for buf.len() bytes.
        let written = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr(), buf.len()) };
        let raw = if written > 1 && written <= buf.len() {
            let bytes: Vec<u8> = buf.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            std::env::temp_dir().to_string_lossy().into_owned()
        };
        std::fs::canonicalize(&raw)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or(raw)
    }

    #[cfg(not(target_os = "macos"))]
    fn user_temp_dir() -> String {
        let raw = std::env::temp_dir();
        std::fs::canonicalize(&raw)
            .unwrap_or(raw)
            .to_string_lossy()
            .into_owned()
    }

    pub(super) fn acquire(key: &str, operation: libc::c_int) -> Result<OwnedFd, ReservationError> {
        let root = reservation_dir();
        let root_c = CString::new(root.clone()).map_err(|_| ReservationError::Unavailable)?;
        // SAFETY: root_c is a valid NUL-terminated path.
        if unsafe { libc::mkdir(root_c.as_ptr(), 0o700) } != 0
            && std::io::Error::last_os_error().raw_os_error() != Some(libc::EEXIST)
        {
            return Err(ReservationError::Unavailable);
        }
        let uid = unsafe { libc::getuid() };
        let meta = std::fs::symlink_metadata(&root).map_err(|_| ReservationError::Unavailable)?;
        if !meta.is_dir() || meta.uid() != uid || (meta.mode() & 0o077) != 0 {
            return Err(ReservationError::Unavailable);
        }

        let digest = super::sha256_hex(key.as_bytes());
        let path = CString::new(format!("{root}/{digest}.lock")).map_err(|_| ReservationError::Unavailable)?;
        // SAFETY: path is a valid NUL-terminated path; the flags don't follow symlinks.
        let raw = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if raw < 0 {
            return Err(ReservationError::Unavailable);
        }
        // SAFETY: raw is a freshly opened descriptor we now own.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let file_meta = std::fs::File::from(fd.try_clone().map_err(|_| ReservationError::Unavailable)?)
            .metadata()
            .map_err(|_| ReservationError::Unavailable)?;
        if !file_meta.is_file()
            || file_meta.uid() != uid
            || file_meta.nlink() != 1
            || (file_meta.mode() & 0o077) != 0
        {
            return Err(ReservationError::Unavailable);
        }
        // SAFETY: valid descriptor.
        if unsafe { libc::flock(fd.as_raw_fd(), operation | libc::LOCK_NB) } != 0 {
            let busy = std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK);
            return Err(if busy {
                ReservationError::Busy
            } else {
                ReservationError::Unavailable
            });
        }
        Ok(fd)
    }
}

/// Lowercase hex SHA-256 (FIPS 180-4). Inlined to keep this module dependency-free.
fn sha256_hex(data: &[u8]) -> String {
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
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }
    state.iter().map(|w| format!("{w:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_fips_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn keys_strip_extension_and_normalize_like_swiftui() {
        assert_eq!(without_extension("/a/b/IMG_0001.CR3"), "/a/b/IMG_0001");
        assert_eq!(without_extension("/a/b.c/IMG"), "/a/b.c/IMG");
        assert_eq!(parent_of("/a/b/IMG.jpg"), "/a/b");
        assert_eq!(normalize_key_component("/Photos/Øya"), "/photos/øya");
        // Decomposed "e\u{301}" becomes precomposed "é" on macOS.
        #[cfg(target_os = "macos")]
        assert_eq!(normalize_key_component("/Cafe\u{301}"), "/caf\u{e9}");
    }

    #[test]
    fn canonical_path_resolves_missing_suffix_against_existing_ancestor() {
        let dir = std::env::temp_dir().join(format!("apa-reservation-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = std::fs::canonicalize(&dir).unwrap();
        let missing = dir.join("not-yet").join("list.txt");
        assert_eq!(
            canonical_path(&missing).unwrap(),
            format!("{}/not-yet/list.txt", real.display())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn photo_leases_exclude_each_other_and_folder_writers() {
        let dir = std::env::temp_dir().join(format!("apa-reservation-lease-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_1.CR3");
        let jpeg = dir.join("IMG_1.JPG");

        let lease = acquire_photo(&raw).unwrap();
        assert!(lease.covers_photo(&jpeg));
        // RAW+JPEG share the photo lock; flock is per open file description, so a second
        // open in the same process conflicts like another process would.
        assert_eq!(acquire_photo(&jpeg).unwrap_err(), ReservationError::Busy);
        // A folder-wide writer waits for photo writers (shared folder lock held).
        assert_eq!(acquire_folder(&dir).unwrap_err(), ReservationError::Busy);
        // Another photo in the same folder is fine.
        let other = acquire_photo(&dir.join("IMG_2.JPG")).unwrap();
        drop(other);
        drop(lease);
        let folder = acquire_folder(&dir).unwrap();
        assert_eq!(acquire_photo(&raw).unwrap_err(), ReservationError::Busy);
        drop(folder);
        assert!(acquire_photo_waiting(&raw, Duration::from_millis(100)).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
