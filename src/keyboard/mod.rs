//! Keyboard model shared with the SwiftUI app: canonical modifiers and chords.
//!
//! See [`chord`] for the platform mapping. Every key handler should read modifiers through
//! [`canonical_modifiers`] (or [`KeyChord::from_keystroke`]) rather than looking at
//! `gpui::Modifiers` directly, so ⌃ never acts as ⌘ on macOS and Ctrl acts as ⌘ elsewhere.

#![allow(dead_code)] // Parts of the chord API are consumed by the profile and menu layers.

pub mod chord;

#[allow(unused_imports)]
pub use chord::{KeyChord, KeyMods, KeyOs, canonical_modifiers};

/// Whether `ks` is exactly canonical ⌘ + `key` (⌘ on macOS, Ctrl elsewhere), for window-level
/// chords such as ⌘W.
pub fn is_command_chord(ks: &gpui::Keystroke, key: &str) -> bool {
    canonical_modifiers(&ks.modifiers) == KeyMods::COMMAND && ks.key.eq_ignore_ascii_case(key)
}
