//! The app-wide keymap: the shortcut profile registry plus the caption-advance keys, held as a
//! GPUI global so the main window, Settings and the menu bar all read the same state.
//!
//! Edit it with `cx.update_global::<Keymap, _>(|k, cx| …)`; observers (`cx.observe_global`)
//! rebuild the menu bar and key equivalents.

use super::caption_advance::CaptionAdvance;
use super::{KeyOs, Profile, Registry};

pub struct Keymap {
    pub registry: Registry,
    pub caption: CaptionAdvance,
}

impl gpui::Global for Keymap {}

impl Keymap {
    /// Loads the user's keymap from the shared preferences (migrating a legacy Rust
    /// `shortcuts.json` once).
    pub fn load_shared() -> Self {
        let os = KeyOs::current();
        Self {
            registry: Registry::load_shared(),
            caption: CaptionAdvance::load(crate::swift_defaults::shared(), os),
        }
    }

    pub fn profile(&self) -> &Profile {
        self.registry.profile()
    }

    pub fn os(&self) -> KeyOs {
        self.registry.os()
    }
}
