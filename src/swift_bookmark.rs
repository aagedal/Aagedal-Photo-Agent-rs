//! Resolving SwiftUI folder bookmarks (`URL.bookmarkData`) to paths.
//!
//! Depends only on external crates, so the MCP binary can include it with `#[path]`.

use std::path::PathBuf;

/// The folder a SwiftUI bookmark points to, resolved without UI or mounting volumes. Rust isn't
/// sandboxed, so it needs the path only, not the security scope. `None` off macOS, where
/// bookmarks can't be resolved.
#[cfg(target_os = "macos")]
pub fn bookmark_path(bytes: &[u8]) -> Option<PathBuf> {
    use core_foundation::base::TCFType;
    use core_foundation::data::CFData;
    use core_foundation::url::CFURL;
    use core_foundation_sys::base::{Boolean, CFRelease, kCFAllocatorDefault};
    use core_foundation_sys::error::CFErrorRef;
    use core_foundation_sys::url::{
        CFURLCreateByResolvingBookmarkData, kCFURLBookmarkResolutionWithoutMountingMask,
        kCFURLBookmarkResolutionWithoutUIMask,
    };
    if bytes.is_empty() {
        return None;
    }
    let data = CFData::from_buffer(bytes);
    let mut stale: Boolean = 0;
    let mut error: CFErrorRef = std::ptr::null_mut();
    // SAFETY: all pointers are valid for the call; the returned URL follows the create rule.
    let url = unsafe {
        CFURLCreateByResolvingBookmarkData(
            kCFAllocatorDefault,
            data.as_concrete_TypeRef(),
            kCFURLBookmarkResolutionWithoutUIMask | kCFURLBookmarkResolutionWithoutMountingMask,
            std::ptr::null(),
            std::ptr::null(),
            &mut stale,
            &mut error,
        )
    };
    if url.is_null() {
        if !error.is_null() {
            // SAFETY: the error was returned under the create rule.
            unsafe { CFRelease(error as _) };
        }
        return None;
    }
    // SAFETY: non-null URL returned under the create rule.
    unsafe { CFURL::wrap_under_create_rule(url) }.to_path()
}

#[cfg(not(target_os = "macos"))]
pub fn bookmark_path(_bytes: &[u8]) -> Option<PathBuf> {
    None
}
