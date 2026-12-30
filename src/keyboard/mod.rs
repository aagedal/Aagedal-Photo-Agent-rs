//! Keyboard model shared with the SwiftUI app: canonical modifiers and chords, the 70 SwiftUI
//! commands plus Rust-only ones, shortcut profiles and presets, and their storage.
//!
//! - [`chord`]: platform mapping. Every key handler reads modifiers through
//!   [`canonical_modifiers`] (or [`KeyChord::from_keystroke`]) rather than looking at
//!   `gpui::Modifiers` directly, so ⌃ never acts as ⌘ on macOS and Ctrl acts as ⌘ elsewhere.
//! - [`command`]: what a shortcut can run.
//! - [`profile`]: bindings, presets, reserved chords and validation.
//! - [`registry`]: the `keyboardShortcutProfile.v1` document, user presets and `.apkeys` files.
//! - [`caption_advance`]: the caption workspace's Save & Next / Write & Next chords.

#![allow(dead_code)] // Parts of the API are consumed by the editor, menus and later streams.

pub mod apple_json;
pub mod caption_advance;
pub mod chord;
pub mod command;
pub mod keymap;
pub mod profile;
pub mod registry;

#[allow(unused_imports)]
pub use chord::{KeyChord, KeyMods, KeyOs, canonical_modifiers};
#[allow(unused_imports)]
pub use command::{Category, Command, CullingAction};
#[allow(unused_imports)]
pub use profile::{Preset, Profile};
#[allow(unused_imports)]
pub use registry::{Registry, UserPreset};
#[allow(unused_imports)]
pub use keymap::Keymap;

/// Whether `ks` is exactly canonical ⌘ + `key` (⌘ on macOS, Ctrl elsewhere), for window-level
/// chords such as ⌘W.
pub fn is_command_chord(ks: &gpui::Keystroke, key: &str) -> bool {
    canonical_modifiers(&ks.modifiers) == KeyMods::COMMAND && ks.key.eq_ignore_ascii_case(key)
}
