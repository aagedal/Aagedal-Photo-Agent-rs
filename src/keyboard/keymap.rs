//! The app-wide keymap: the shortcut profile registry plus the caption-advance keys, held as a
//! GPUI global so the main window, Settings and the menu bar all read the same state.
//!
//! Edit it with `cx.update_global::<Keymap, _>(|k, cx| …)`; observers (`cx.observe_global`)
//! rebuild the menu bar and key equivalents.

use super::caption_advance::CaptionAdvance;
use super::{Command, KeyOs, Profile, Registry};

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

    /// The shortcut a menu or tooltip shows for `command` ("⌘⌫", "Ctrl+Backspace"), if bound.
    pub fn label_for(&self, command: Command) -> Option<String> {
        let os = self.os();
        self.profile()
            .display_chord(command, os)
            .map(|chord| chord.display_name_for(os))
    }
}
