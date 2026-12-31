//! Video keys, after SwiftUI's Full Screen viewer (`FullScreenImageView`): while a video is
//! playing in the video player, K plays or pauses, J / L seek back or forward five seconds, and
//! , / . step one frame. M (mute) reports that this player is silent: it shows decoded frames
//! and plays no audio.

use super::commands::{ContextKeyLayer, KeyOutcome, KeyPress};
use super::*;
use crate::keyboard::KeyMods;

/// SwiftUI's J / L seek.
const SEEK_SECONDS: f64 = 5.0;

pub(super) const VIDEO_PLAYER_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "video-player",
    is_active: |app| app.show_video_player_modal && app.video_metadata.is_some() && app.video_active_path.is_some(),
    handle: handle_video_key,
};

/// One frame at the video's rate (30 fps when unknown).
pub(crate) fn frame_duration(fps: f64) -> f64 {
    if fps.is_finite() && fps > 0.0 { 1.0 / fps } else { 1.0 / 30.0 }
}

fn handle_video_key(
    app: &mut PhotoApp,
    press: &KeyPress,
    _window: &mut Window,
    cx: &mut Context<PhotoApp>,
) -> KeyOutcome {
    let held = KeyMods::COMMAND.bits() | KeyMods::OPTION.bits() | KeyMods::CONTROL.bits();
    if press.chord.modifiers.bits() & held != 0 {
        return KeyOutcome::Ignored;
    }
    let fps = app.video_metadata.as_ref().map(|m| m.fps).unwrap_or(0.0);
    match press.chord.key.as_str() {
        "k" if !press.is_repeat => app.toggle_video_playback(cx),
        "m" if !press.is_repeat => {
            app.status_message = tr!("This video player plays no audio").to_string();
            cx.notify();
        }
        "j" => app.seek_video_by(-SEEK_SECONDS, false, cx),
        "l" => app.seek_video_by(SEEK_SECONDS, false, cx),
        "," => app.seek_video_by(-frame_duration(fps), true, cx),
        "." => app.seek_video_by(frame_duration(fps), true, cx),
        "k" | "m" => {}
        _ => return KeyOutcome::Ignored,
    }
    KeyOutcome::Handled
}

impl PhotoApp {
    /// Seeks relative to the current position; a frame step pauses playback first.
    fn seek_video_by(&mut self, delta_secs: f64, pause: bool, cx: &mut Context<Self>) {
        if pause && self.video_playing {
            self.toggle_video_playback(cx);
        }
        let target = self.video_position_secs + delta_secs;
        self.seek_video_frame(target, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_steps_use_the_video_rate() {
        assert!((frame_duration(25.0) - 0.04).abs() < 1e-9);
        assert!((frame_duration(0.0) - 1.0 / 30.0).abs() < 1e-9);
        assert!((frame_duration(f64::NAN) - 1.0 / 30.0).abs() < 1e-9);
    }
}
