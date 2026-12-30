//! Secrets shared with SwiftUI's `KeychainService` (docs/parity/gap-data-compat.md K1, D14).
//!
//! SwiftUI stores generic passwords in the login keychain under service
//! `"Aagedal Photo Agent"`: FTP passwords as `ftpConnection-<UUID>` and the C2PA signing key
//! PEM as `c2pa_private_key`, added with `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`. Rust
//! uses the same queries, so either app reads what the other saved. macOS asks once before
//! Rust may read an item SwiftUI created ("Always Allow").
//!
//! With `AAGEDAL_PHOTO_AGENT_DATA_DIR` set (tests, dev runs), [`Keychain::shared`] uses a
//! private file in that directory instead, so the real keychain is never touched. Off macOS
//! there is no shared keychain; callers keep their previous storage.

use std::path::PathBuf;

use anyhow::Result;

pub const SERVICE: &str = "Aagedal Photo Agent";
pub const C2PA_PRIVATE_KEY_ACCOUNT: &str = "c2pa_private_key";

/// SwiftUI `FTPConnection.keychainKey`.
pub fn ftp_account(connection_id: &str) -> String {
    format!("ftpConnection-{connection_id}")
}

enum Backend {
    #[cfg(target_os = "macos")]
    System { service: String },
    /// A 0600 JSON file (data-dir override).
    File(PathBuf),
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Unavailable,
}

pub struct Keychain {
    backend: Backend,
}

impl Keychain {
    /// The keychain SwiftUI uses (or the data-dir override's private file).
    pub fn shared() -> Self {
        if let Some(dir) = crate::app_paths::data_dir_override() {
            return Self::file(dir.join("rust-state").join("keychain-dev.json"));
        }
        #[cfg(target_os = "macos")]
        {
            Self::system(SERVICE)
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {
                backend: Backend::Unavailable,
            }
        }
    }

    /// The system keychain under another service name (tests use a throwaway one).
    #[cfg(target_os = "macos")]
    pub fn system(service: &str) -> Self {
        Self {
            backend: Backend::System {
                service: service.to_string(),
            },
        }
    }

    pub fn file(path: PathBuf) -> Self {
        Self {
            backend: Backend::File(path),
        }
    }

    /// False off macOS (no shared secret store).
    pub fn is_available(&self) -> bool {
        !matches!(self.backend, Backend::Unavailable)
    }

    /// True when the item exists. Reads attributes only, so macOS doesn't ask for access.
    pub fn contains(&self, account: &str) -> bool {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::System { service } => system::contains(service, account),
            Backend::File(path) => file_map(path).contains_key(account),
            Backend::Unavailable => false,
        }
    }

    pub fn load(&self, account: &str) -> Option<String> {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::System { service } => system::load(service, account),
            Backend::File(path) => file_map(path).remove(account),
            Backend::Unavailable => None,
        }
    }

    /// Creates or updates the item, like `KeychainService.save(password:forKey:)`.
    pub fn save(&self, account: &str, secret: &str) -> Result<()> {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::System { service } => system::save(service, account, secret),
            Backend::File(path) => {
                let mut map = file_map(path);
                map.insert(account.to_string(), secret.to_string());
                write_file_map(path, &map)
            }
            Backend::Unavailable => Err(anyhow::anyhow!("No keychain on this platform")),
        }
    }

    /// Deletes the item; a missing item is not an error.
    pub fn delete(&self, account: &str) -> Result<()> {
        match &self.backend {
            #[cfg(target_os = "macos")]
            Backend::System { service } => system::delete(service, account),
            Backend::File(path) => {
                let mut map = file_map(path);
                if map.remove(account).is_some() {
                    write_file_map(path, &map)?;
                }
                Ok(())
            }
            Backend::Unavailable => Ok(()),
        }
    }
}

fn file_map(path: &std::path::Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_file_map(
    path: &std::path::Path,
    map: &std::collections::BTreeMap<String, String>,
) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(map)?;
    crate::swift_codable::write_atomic(path, &bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod system {
    use anyhow::{Result, anyhow};
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::CFData;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use core_foundation_sys::base::{CFTypeRef, OSStatus};
    use core_foundation_sys::string::CFStringRef;
    use security_framework_sys::access_control::kSecAttrAccessibleWhenUnlockedThisDeviceOnly;
    use security_framework_sys::base::{errSecDuplicateItem, errSecItemNotFound, errSecSuccess};
    use security_framework_sys::item::{
        kSecAttrAccount, kSecAttrService, kSecClass, kSecClassGenericPassword, kSecReturnData,
        kSecValueData,
    };
    use security_framework_sys::keychain_item::{
        SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate,
    };

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecAttrAccessible: CFStringRef;
    }

    fn key(constant: CFStringRef) -> CFString {
        // SAFETY: Security framework constants are valid, immortal CFStrings.
        unsafe { CFString::wrap_under_get_rule(constant) }
    }

    fn query(service: &str, account: &str) -> Vec<(CFString, CFType)> {
        vec![
            (
                key(unsafe { kSecClass }),
                key(unsafe { kSecClassGenericPassword }).as_CFType(),
            ),
            (
                key(unsafe { kSecAttrService }),
                CFString::new(service).as_CFType(),
            ),
            (
                key(unsafe { kSecAttrAccount }),
                CFString::new(account).as_CFType(),
            ),
        ]
    }

    fn dict(pairs: &[(CFString, CFType)]) -> CFDictionary<CFString, CFType> {
        CFDictionary::from_CFType_pairs(pairs)
    }

    fn check(status: OSStatus, action: &str) -> Result<()> {
        if status == errSecSuccess {
            Ok(())
        } else {
            Err(anyhow!("Keychain {action} failed (status {status})"))
        }
    }

    pub fn contains(service: &str, account: &str) -> bool {
        // No kSecReturnData: an attribute lookup needs no access approval.
        // SAFETY: valid dictionary; no result requested.
        let status = unsafe {
            SecItemCopyMatching(
                dict(&query(service, account)).as_concrete_TypeRef(),
                std::ptr::null_mut(),
            )
        };
        status == errSecSuccess
    }

    pub fn load(service: &str, account: &str) -> Option<String> {
        let mut pairs = query(service, account);
        pairs.push((
            key(unsafe { kSecReturnData }),
            CFBoolean::true_value().as_CFType(),
        ));
        let mut result: CFTypeRef = std::ptr::null();
        // SAFETY: valid dictionary; the result follows the create rule.
        let status =
            unsafe { SecItemCopyMatching(dict(&pairs).as_concrete_TypeRef(), &mut result) };
        if status != errSecSuccess || result.is_null() {
            return None;
        }
        // SAFETY: kSecReturnData with the default match limit returns one CFData.
        let data = unsafe { CFType::wrap_under_create_rule(result) }.downcast_into::<CFData>()?;
        String::from_utf8(data.bytes().to_vec()).ok()
    }

    pub fn save(service: &str, account: &str, secret: &str) -> Result<()> {
        let data = CFData::from_buffer(secret.as_bytes());
        let pairs = query(service, account);
        let update = [(key(unsafe { kSecValueData }), data.as_CFType())];
        // SAFETY: valid dictionaries.
        let status = unsafe {
            SecItemUpdate(
                dict(&pairs).as_concrete_TypeRef(),
                dict(&update).as_concrete_TypeRef(),
            )
        };
        if status == errSecSuccess {
            return Ok(());
        }
        if status != errSecItemNotFound {
            return check(status, "update");
        }
        let mut add = pairs;
        add.push((key(unsafe { kSecValueData }), data.as_CFType()));
        add.push((
            key(unsafe { kSecAttrAccessible }),
            key(unsafe { kSecAttrAccessibleWhenUnlockedThisDeviceOnly }).as_CFType(),
        ));
        // SAFETY: valid dictionary; no result requested.
        let status = unsafe { SecItemAdd(dict(&add).as_concrete_TypeRef(), std::ptr::null_mut()) };
        if status == errSecDuplicateItem {
            return check(
                unsafe {
                    SecItemUpdate(
                        dict(&query(service, account)).as_concrete_TypeRef(),
                        dict(&update).as_concrete_TypeRef(),
                    )
                },
                "update",
            );
        }
        check(status, "add")
    }

    pub fn delete(service: &str, account: &str) -> Result<()> {
        // SAFETY: valid dictionary.
        let status = unsafe { SecItemDelete(dict(&query(service, account)).as_concrete_TypeRef()) };
        if status == errSecItemNotFound {
            return Ok(());
        }
        check(status, "delete")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_backend_round_trips_with_private_permissions() {
        let dir =
            std::env::temp_dir().join(format!("apa-keychain-{}", crate::swift_codable::new_uuid()));
        let keychain = Keychain::file(dir.join("keychain.json"));
        assert_eq!(keychain.load("a"), None);
        keychain.save("a", "one").unwrap();
        keychain.save("a", "two").unwrap();
        assert_eq!(keychain.load("a").as_deref(), Some("two"));
        assert!(keychain.contains("a"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("keychain.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        keychain.delete("a").unwrap();
        keychain.delete("a").unwrap();
        assert_eq!(keychain.load("a"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Uses a throwaway service in the login keychain and removes its item afterwards.
    #[cfg(target_os = "macos")]
    #[test]
    fn system_keychain_round_trips_in_a_throwaway_service() {
        let service = format!(
            "com.aagedal.photo-agent.rust-tests.{}",
            crate::swift_codable::new_uuid()
        );
        let keychain = Keychain::system(&service);
        let account = ftp_account("00000000-0000-4000-8000-000000000001");
        if keychain.save(&account, "first").is_err() {
            eprintln!("Login keychain unavailable (locked or headless); skipping.");
            return;
        }
        keychain.save(&account, "second").unwrap();
        assert!(keychain.contains(&account));
        let loaded = keychain.load(&account);
        keychain.delete(&account).unwrap();
        assert_eq!(loaded.as_deref(), Some("second"));
        assert_eq!(keychain.load(&account), None);
        keychain.delete(&account).unwrap();
    }
}
