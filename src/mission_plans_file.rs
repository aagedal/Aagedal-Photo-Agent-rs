//! Where SwiftUI keeps `mission_plans.json` and how writers announce changes to it, shared by
//! the app ([`crate::mission_compat`]) and the MCP helper ([`crate::mcp_planning`]).
//!
//! Every writer (SwiftUI's `MissionPlanPersistenceService`, SwiftUI's `MCPPlanningLibrary`, this
//! app and its helper) holds the `folder:` reservation of the file's directory
//! ([`crate::reservation_lock::acquire_folder`]) while it reads, modifies and atomically
//! replaces the file, then posts [`CHANGED_NOTIFICATION`] so a running SwiftUI app reloads.
//! There is no mutation journal: the reservation plus read-modify-write is the whole protocol.
//!
//! Depends only on [`crate::app_paths`] and external crates, so the MCP binary can include it.

#![allow(dead_code)]

use std::path::PathBuf;

/// SwiftUI's `mission_plans.json` file name.
pub const FILE_NAME: &str = "mission_plans.json";

/// Distributed notification SwiftUI's `MissionPlanStore` observes to reload after another
/// process rewrote `mission_plans.json` (`MCPPlanningLibrary.didChangeNotification`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const CHANGED_NOTIFICATION: &str = "com.aagedal.photo-agent.mission-plans-changed";

/// `…/Application Support/AagedalPhotoAgent/mission_plans.json` (or the data-dir override).
pub fn path() -> PathBuf {
    crate::app_paths::swift_secondary_support_dir().join(FILE_NAME)
}

/// Tells a running SwiftUI app to reload `mission_plans.json` (macOS only).
pub fn post_changed() {
    #[cfg(target_os = "macos")]
    {
        use core_foundation::base::TCFType;
        use core_foundation::string::CFString;
        use core_foundation_sys::notification_center::{
            CFNotificationCenterGetDistributedCenter, CFNotificationCenterPostNotification,
        };
        let name = CFString::new(CHANGED_NOTIFICATION);
        // SAFETY: the distributed center is a process-wide singleton; `name` outlives the call.
        unsafe {
            CFNotificationCenterPostNotification(
                CFNotificationCenterGetDistributedCenter(),
                name.as_concrete_TypeRef(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            );
        }
    }
}
