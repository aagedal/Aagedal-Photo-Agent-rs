//! Hold ⌘D in Develop to mute the current layer, after SwiftUI's `EditWorkspaceView`
//! key handler and `DevelopTransientPreviewCoordinator.beginLayerMute` / `endLayerMute`:
//!
//! - With a mask selected (and enabled), only that mask is hidden; otherwise the global
//!   adjustments are muted and the masks, watermarks, crop and HDR mode stay.
//! - Repeated key-downs keep the first target. ⌘D is consumed in Develop whatever it
//!   mutes, so its menu command (Duplicate) never runs there as well.
//! - Releasing D (with or without ⌘), releasing ⌘, or the window losing focus restores the
//!   preview (SwiftUI `releaseHeldDevelopInput`).
//!
//! Other workspaces keep ⌘D's profile command. A profile that moves ⌘D to another command
//! gives up the gesture, as in SwiftUI (`hasDevelopContextOverride`).

use super::commands::KeyPress;
use super::*;
use crate::edits::EditSettings;
use crate::keyboard::{Command, KeyChord, KeyMods};
use crate::layer_id::LayerId;
use gpui::ModifiersChangedEvent;

/// What a held ⌘D mutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerMuteTarget {
    /// No mask selected: the global adjustments.
    Global,
    /// The selected mask.
    Mask(LayerId),
}

/// The ⌘D hold chord.
pub(crate) fn layer_mute_chord() -> KeyChord {
    KeyChord::new("d", KeyMods::COMMAND)
}

/// Whether the profile leaves ⌘D to the Develop gesture: unbound, or bound to Duplicate.
pub(crate) fn profile_allows_layer_mute(profile: &crate::keyboard::Profile) -> bool {
    matches!(profile.command_for(&layer_mute_chord()), None | Some(Command::DuplicateSelected))
}

/// SwiftUI `DevelopTransientPreviewCoordinator.project` for a layer mute.
pub(crate) fn project_layer_mute(settings: &EditSettings, target: LayerMuteTarget) -> EditSettings {
    match target {
        LayerMuteTarget::Global => EditSettings {
            rotation_quarter_turns: settings.rotation_quarter_turns,
            straighten_degrees: settings.straighten_degrees,
            flip_horizontal: settings.flip_horizontal,
            flip_vertical: settings.flip_vertical,
            crop: settings.crop,
            // Privacy edits never switch off with the global adjustments.
            redactions: settings.redactions.clone(),
            anonymizer: settings.anonymizer.clone(),
            layers: settings.layers.clone(),
            watermarks: settings.watermarks.clone(),
            layer_order: settings.layer_order.clone(),
            hdr_enabled: settings.hdr_enabled,
            hdr_headroom_stops: settings.hdr_headroom_stops,
            raw_decode_profile: settings.raw_decode_profile,
            ..Default::default()
        },
        LayerMuteTarget::Mask(id) => {
            let mut out = settings.clone();
            if let Some(layer) = out.layers.iter_mut().find(|l| l.id == id) {
                layer.enabled = false;
            }
            out
        }
    }
}

impl PhotoApp {
    /// ⌘D key-down in Develop. Returns `true` when the press belongs to the gesture.
    pub(super) fn begin_layer_mute_key(&mut self, press: &KeyPress, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.mode != ViewMode::Edit
            || press.chord != layer_mute_chord()
            || !profile_allows_layer_mute(cx.global::<Keymap>().profile())
        {
            return false;
        }
        if self.structure.develop.layer_mute.is_some() || self.working.is_none() {
            return true;
        }
        let settings = self.current_edits();
        let target = match self.selected_layer_id {
            Some(id) if settings.layers.iter().any(|l| l.id == id) => {
                // A disabled mask has nothing to hide; the press is still consumed.
                if !settings.layers.iter().any(|l| l.id == id && l.enabled) {
                    return true;
                }
                LayerMuteTarget::Mask(id)
            }
            _ => LayerMuteTarget::Global,
        };
        self.structure.develop.layer_mute = Some(target);
        self.reprocess_preview(window, cx);
        cx.notify();
        true
    }

    /// Ends a held layer mute. Returns whether one was active.
    pub(super) fn end_layer_mute(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.structure.develop.layer_mute.take().is_none() {
            return false;
        }
        if self.mode == ViewMode::Edit {
            self.reprocess_preview(window, cx);
        }
        cx.notify();
        true
    }

    /// Releasing ⌘ ends the gesture even when AppKit swallows D's key-up (macOS sends no
    /// key-up for a key released while ⌘ is down).
    pub(super) fn layer_mute_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.structure.develop.layer_mute.is_some()
            && !crate::shortcuts::ShortcutModifiers::from_gpui(&event.modifiers).primary
        {
            self.end_layer_mute(window, cx);
        }
    }

    /// SwiftUI `releaseHeldDevelopInput`: a key-up may land in another window or app, so
    /// losing focus restores every press-and-hold preview.
    pub(super) fn observe_held_input_release(window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_activation(window, |app, window, cx| {
            if window.is_window_active() {
                return;
            }
            let had_hold = app.hold_mute_edits || app.hold_show_original_uncropped;
            app.hold_mute_edits = false;
            app.hold_show_original_uncropped = false;
            app.release_develop_space();
            let had_mute = app.end_layer_mute(window, cx);
            if had_hold && !had_mute {
                if app.mode == ViewMode::Edit {
                    app.reprocess_preview(window, cx);
                } else if let Some(old) = app.rendered_preview.take() {
                    let _ = window.drop_image(old);
                }
                cx.notify();
            }
        })
        .detach();
    }

    /// The settings the Develop preview renders while ⌘D is held, if it is.
    pub(super) fn layer_muted_preview_settings(&self, settings: &EditSettings) -> Option<EditSettings> {
        let target = self.structure.develop.layer_mute?;
        let projected = project_layer_mute(settings, target);
        Some(match target {
            // Section mutes still apply under a single muted mask.
            LayerMuteTarget::Mask(_) => projected.with_muted_sections(&self.develop_muted_sections),
            LayerMuteTarget::Global => projected,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::{MaskKind, MaskLayer};
    use crate::keyboard::{KeyOs, Preset};

    fn settings_with_mask() -> (EditSettings, LayerId) {
        let mut s = EditSettings { exposure: 1.5, contrast: 20.0, ..Default::default() };
        let id = LayerId::new();
        let mut layer = MaskLayer::new(id, MaskKind::Radial, "Radial".into());
        layer.exposure = 0.7;
        s.layers.push(layer);
        (s, id)
    }

    #[test]
    fn global_mute_keeps_masks_and_geometry() {
        let (mut s, id) = settings_with_mask();
        s.rotation_quarter_turns = 1;
        s.hdr_enabled = true;
        let out = project_layer_mute(&s, LayerMuteTarget::Global);
        assert_eq!(out.exposure, 0.0);
        assert_eq!(out.contrast, 0.0);
        assert_eq!(out.rotation_quarter_turns, 1);
        assert!(out.hdr_enabled);
        assert!(out.layers.iter().any(|l| l.id == id && l.enabled));
    }

    #[test]
    fn mask_mute_hides_only_that_mask() {
        let (s, id) = settings_with_mask();
        let out = project_layer_mute(&s, LayerMuteTarget::Mask(id));
        assert_eq!(out.exposure, 1.5);
        assert!(out.layers.iter().all(|l| l.id != id || !l.enabled));
        // The source is untouched.
        assert!(s.layers[0].enabled);
    }

    #[test]
    fn chord_is_left_to_duplicate_or_unbound() {
        let mut profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        assert!(profile_allows_layer_mute(&profile));
        assert_eq!(crate::keyboard::profile::modifier_gestures(&profile, KeyOs::Mac)[0].0, "⌘D (hold)");
        profile.unassign(&layer_mute_chord());
        assert!(profile_allows_layer_mute(&profile));
        profile.set(Some(layer_mute_chord()), Command::RenameSelected, 0);
        assert!(!profile_allows_layer_mute(&profile));
        assert!(!crate::keyboard::profile::modifier_gestures(&profile, KeyOs::Mac).iter().any(|g| g.0.contains('D')));
    }
}
