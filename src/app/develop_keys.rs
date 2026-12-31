//! Develop keys that belong to a control rather than the workspace, after SwiftUI's
//! `EditSlider` (arrow-key stepping), `CurveEditorView` (Delete removes the selected point) and
//! the Develop hand tool (hold Space and drag to pan):
//!
//! - A clicked slider keeps keyboard focus until the next click elsewhere; ↑ / ↓ step it
//!   (⇧ steps 10×). A held key previews each step and saves once it settles, as one undo step.
//! - A clicked tone-curve point is selected; ⌫ / ⌦ remove it (reset it onto the straight line,
//!   since this curve has fixed points). Endpoints stay, as in SwiftUI.
//! - Space held over Develop turns a drag on the zoomed photo into a pan, whatever tool is
//!   active.

use super::commands::{ContextKeyLayer, KeyOutcome, KeyPress};
use super::context_menu::CtxItem;
use super::*;
use crate::edits::{CurveChannel, DEFAULT_TONE_CURVE};
use crate::keyboard::KeyMods;

/// How long a held arrow key must pause before its steps are saved.
const STEP_SETTLE: std::time::Duration = std::time::Duration::from_millis(400);

pub(super) const DEVELOP_CONTROL_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "develop-controls",
    is_active: |app| app.mode == ViewMode::Edit,
    handle: handle_develop_key,
};

#[derive(Default)]
pub(crate) struct DevelopKeyState {
    pub(crate) focused_slider: Option<SliderParam>,
    pub(crate) selected_curve_point: Option<(CurveChannel, usize)>,
    /// Space is held: a drag on the zoomed photo pans.
    pub(crate) space_held: bool,
    /// ⌘D is held: the preview mutes this layer (`develop_layer_mute`).
    pub(crate) layer_mute: Option<super::develop_layer_mute::LayerMuteTarget>,
    step_generation: u64,
}

/// The slider's own step: hundredths for the stop-based sliders, whole units elsewhere.
fn slider_step(param: SliderParam) -> f32 {
    match param {
        SliderParam::Exposure | SliderParam::HdrHeadroom => 0.01,
        _ => 1.0,
    }
}

/// SwiftUI `EditSliderStepping.steppedValue`: one step is the slider's step but at least 1/200
/// of its range (×10 with ⇧), snapped to the step and clamped.
pub(crate) fn stepped_slider_value(param: SliderParam, value: f32, direction: i32, large: bool) -> f32 {
    let (min, max) = param.range();
    let span = max - min;
    if span <= 0.0 || direction == 0 {
        return value;
    }
    let step = slider_step(param);
    let unit = step.max(span / 200.0) * if large { 10.0 } else { 1.0 };
    let raw = (value + direction.signum() as f32 * unit).clamp(min, max);
    ((raw / step).round() * step).clamp(min, max)
}

fn is_curve_endpoint(idx: usize) -> bool {
    idx == 0 || idx + 1 == DEFAULT_TONE_CURVE.len()
}

fn handle_develop_key(
    app: &mut PhotoApp,
    press: &KeyPress,
    window: &mut Window,
    cx: &mut Context<PhotoApp>,
) -> KeyOutcome {
    if app.begin_layer_mute_key(press, window, cx) {
        return KeyOutcome::Handled;
    }
    let m = press.chord.modifiers;
    let held = KeyMods::COMMAND.bits() | KeyMods::OPTION.bits() | KeyMods::CONTROL.bits();
    if m.bits() & held != 0 {
        return KeyOutcome::Ignored;
    }
    match press.chord.key.as_str() {
        "space" => {
            if !app.structure.develop.space_held {
                app.structure.develop.space_held = true;
                cx.notify();
            }
            KeyOutcome::Handled
        }
        key @ ("up" | "down") if app.structure.develop.focused_slider.is_some() => {
            let direction = if key == "up" { 1 } else { -1 };
            app.step_focused_slider(direction, m.contains(KeyMods::SHIFT), press.is_repeat, window, cx);
            KeyOutcome::Handled
        }
        "delete" | "forwarddelete" if m == KeyMods::NONE => match app.structure.develop.selected_curve_point {
            Some((channel, idx)) => {
                if !press.is_repeat {
                    app.remove_curve_point(channel, idx, window, cx);
                }
                KeyOutcome::Handled
            }
            None => KeyOutcome::Ignored,
        },
        _ => KeyOutcome::Ignored,
    }
}

impl PhotoApp {
    /// Any click: the clicked control takes focus again in its own handler.
    pub(crate) fn clear_develop_control_focus(&mut self) {
        let state = &mut self.structure.develop;
        state.focused_slider = None;
        state.selected_curve_point = None;
    }

    /// Space released (from the key-up handler).
    pub(crate) fn release_develop_space(&mut self) {
        self.structure.develop.space_held = false;
    }

    fn step_focused_slider(
        &mut self,
        direction: i32,
        large: bool,
        is_repeat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(param) = self.structure.develop.focused_slider else { return };
        let current = self.slider_current_value(param);
        let next = stepped_slider_value(param, current, direction, large);
        if next == current {
            return;
        }
        // The first press records the undo step and saves; repeats preview and save once
        // they settle.
        self.set_slider_value(param, next, !is_repeat, window, cx);
        if !is_repeat || param.is_tool_slider() {
            return;
        }
        self.structure.develop.step_generation += 1;
        let generation = self.structure.develop.step_generation;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(STEP_SETTLE).await;
            let _ = this.update(cx, |app, _| {
                if app.structure.develop.step_generation == generation {
                    app.persist_current_edits_to_xmp();
                }
            });
        })
        .detach();
    }

    /// Removes a tone-curve point: puts it back on the straight line.
    pub(crate) fn remove_curve_point(
        &mut self,
        channel: CurveChannel,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_curve_endpoint(idx) || idx >= DEFAULT_TONE_CURVE.len() {
            return;
        }
        let default = DEFAULT_TONE_CURVE[idx];
        self.update_current_edits(|s| s.curve_for_channel_mut(channel)[idx] = default, true, window, cx);
        self.structure.develop.selected_curve_point = None;
    }

    /// The curve point menu (SwiftUI `CurveEditorView`): Remove Point.
    pub(crate) fn open_curve_point_menu(
        &mut self,
        idx: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let channel = self.active_curve_channel;
        let moved = self
            .current_edits()
            .curve_for_channel(channel)
            .get(idx)
            .is_some_and(|v| (v - DEFAULT_TONE_CURVE[idx]).abs() > 1e-4);
        let items = vec![
            CtxItem::action(tr!("Remove Point"), move |app, window, cx| app.remove_curve_point(channel, idx, window, cx))
                .enabled(moved && !is_curve_endpoint(idx)),
        ];
        self.open_context_menu(position, items, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_steps_follow_swiftui() {
        // ±100 sliders: one unit, ten with Shift, clamped at the ends.
        assert_eq!(stepped_slider_value(SliderParam::Contrast, 10.0, 1, false), 11.0);
        assert_eq!(stepped_slider_value(SliderParam::Contrast, 10.0, -1, true), 0.0);
        assert_eq!(stepped_slider_value(SliderParam::Contrast, 99.5, 1, false), 100.0);
        // Exposure (±6 EV): 1/200 of the range, snapped to hundredths.
        let up = stepped_slider_value(SliderParam::Exposure, 0.0, 1, false);
        assert!((up - 0.06).abs() < 1e-5, "{up}");
        let big = stepped_slider_value(SliderParam::Exposure, 0.0, 1, true);
        assert!((big - 0.6).abs() < 1e-5, "{big}");
        assert!(is_curve_endpoint(0) && is_curve_endpoint(DEFAULT_TONE_CURVE.len() - 1) && !is_curve_endpoint(2));
    }
}
