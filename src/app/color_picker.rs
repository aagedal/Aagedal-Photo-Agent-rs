//! A small kit colour picker standing in for SwiftUI's `ColorPicker` (no opacity): a well that
//! opens a popover with kit presets, a hue row, shades of the current hue and a hex field.
//! Used by Match Setup's kit header and inline creator and by the Teams library editor.

use super::teams_names::TnField;
use super::*;
use gpui::{anchored, deferred};
use crate::teams::KitColor;

/// What a picked colour is written to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ColorTarget {
    /// A selected team's kit in Match Setup (saved with Save & Resolve).
    MatchKit { team_id: String },
    /// Match Setup's inline creator.
    Creator,
    /// A team in the Teams library editor.
    Team { team_id: String, kit: KitSlot },
    /// One of a team's emblem colours in the Teams library editor.
    TeamEmblem { team_id: String, index: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KitSlot {
    Primary,
    Secondary,
    Goalkeeper,
}

#[derive(Debug, Clone)]
pub(crate) struct ColorPickerState {
    pub target: ColorTarget,
    pub color: KitColor,
    pub hex: TextFieldBuffer,
}

/// Common kit colours (white, black, reds, blues, greens, yellows, …).
const PRESETS: [u32; 18] = [
    0xffffff, 0x111111, 0x8e8e93, 0xd71920, 0x7a1f2b, 0xf28c28, 0xffd400, 0xc9a227, 0x2e9e44,
    0x0b5d2a, 0x6cb4ee, 0x1f5fbf, 0x0b1f4b, 0x6a2c91, 0xe75480, 0x1aa39a, 0x7b3f00, 0xa7e8f0,
];

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

fn rgb_to_hue(rgb: [f32; 3]) -> f32 {
    let [r, g, b] = rgb;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if d <= f32::EPSILON {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h / 6.0
}

/// `#RRGGBB` or `RRGGBB` (also `#RGB`) to a colour.
pub(crate) fn parse_hex(text: &str) -> Option<KitColor> {
    let t = text.trim().trim_start_matches('#');
    let full = match t.len() {
        3 => t.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => t.to_string(),
        _ => return None,
    };
    u32::from_str_radix(&full, 16).ok().map(KitColor::from_hex)
}

pub(crate) fn hex_label(color: KitColor) -> String {
    format!("#{:06X}", color.to_hex())
}

impl PhotoApp {
    pub(crate) fn open_color_picker(&mut self, target: ColorTarget, color: KitColor) {
        let mut hex = TextFieldBuffer::single_line(hex_label(color));
        hex.set_value(hex_label(color));
        self.teams_names.color_picker = Some(ColorPickerState { target, color, hex });
    }

    /// Writes the colour to its target and keeps the popover open.
    pub(crate) fn pick_color(&mut self, color: KitColor, cx: &mut Context<Self>) {
        let Some(state) = self.teams_names.color_picker.as_mut() else { return };
        state.color = color;
        if self.active_input != Some(InputFieldId::TeamsNames(TnField::ColorHex)) {
            state.hex.set_value(hex_label(color));
        }
        let target = state.target.clone();
        match target {
            ColorTarget::MatchKit { team_id } => {
                if let Some(d) = self.sports.match_setup.as_mut() {
                    d.set_kit_color(&self.team_store, &team_id, color);
                }
            }
            ColorTarget::Creator => {
                if let Some(c) = self.sports.match_setup.as_mut().and_then(|d| d.creator.as_mut()) {
                    c.primary_color = color;
                }
            }
            ColorTarget::Team { team_id, kit } => {
                if let Some(team) = self.team_store.team_mut(&team_id) {
                    match kit {
                        KitSlot::Primary => team.primary_color = color,
                        KitSlot::Secondary => team.secondary_color = Some(color),
                        KitSlot::Goalkeeper => team.goalkeeper_color = Some(color),
                    }
                    self.schedule_team_library_save(cx);
                }
            }
            ColorTarget::TeamEmblem { team_id, index } => self.set_team_emblem_color(&team_id, index, color, cx),
        }
        cx.notify();
    }

    pub(super) fn color_picker_hex_changed(&mut self, cx: &mut Context<Self>) {
        let Some(color) = self
            .teams_names
            .color_picker
            .as_ref()
            .and_then(|s| parse_hex(&s.hex.value))
        else {
            return;
        };
        self.pick_color(color, cx);
    }

    /// The colour well: a swatch that opens the picker for `target`. `id` must be unique.
    pub(crate) fn render_color_well(
        &self,
        id: impl Into<SharedString>,
        target: ColorTarget,
        color: KitColor,
        size: f32,
        help: Option<String>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let id: SharedString = id.into();
        let [r, g, b] = color.rgb();
        let open = self
            .teams_names
            .color_picker
            .as_ref()
            .is_some_and(|s| s.target == target);
        let target_click = target.clone();
        let well = div()
            .id(ElementId::Name(id))
            .w(px(size * 1.6))
            .h(px(size))
            .rounded(px(4.0))
            .border_1()
            .border_color(if open { rgb(ACCENT_BLUE) } else { rgb(0x55555f) })
            .p(px(2.0))
            .cursor_pointer()
            .child(
                div()
                    .size_full()
                    .rounded(px(2.0))
                    .bg(gpui::Rgba { r, g, b, a: 1.0 }),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                if app
                    .teams_names
                    .color_picker
                    .as_ref()
                    .is_some_and(|s| s.target == target_click)
                {
                    app.teams_names.color_picker = None;
                } else {
                    app.open_color_picker(target_click.clone(), color);
                }
                cx.notify();
            }))
            .when_some(help, |d, help| d.tooltip(make_tooltip(help)));
        div()
            .child(well)
            .when(open, |d| {
                d.child(
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.0))
                            .child(self.render_color_popover(cx)),
                    )
                    .with_priority(3),
                )
            })
            .into_any_element()
    }

    fn render_color_popover(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(state) = self.teams_names.color_picker.as_ref() else {
            return div().into_any_element();
        };
        let current = state.color;
        let hue = rgb_to_hue(current.rgb());
        let swatch = |id: String, color: KitColor, cx: &mut Context<Self>| {
            let [r, g, b] = color.rgb();
            let selected = color.to_hex() == current.to_hex();
            div()
                .id(ElementId::Name(id.into()))
                .size(px(20.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(if selected { rgb(0xffffff) } else { rgb(0x44444c) })
                .bg(gpui::Rgba { r, g, b, a: 1.0 })
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| app.pick_color(color, cx)))
        };
        let presets: Vec<_> = PRESETS
            .iter()
            .enumerate()
            .map(|(i, hex)| swatch(format!("kit-preset-{i}"), KitColor::from_hex(*hex), cx))
            .collect();
        let hues: Vec<_> = (0..18)
            .map(|i| {
                let c = KitColor::from_rgb(hsv_to_rgb(i as f32 / 18.0, 0.85, 0.9));
                swatch(format!("kit-hue-{i}"), c, cx)
            })
            .collect();
        let shades: Vec<_> = [(0.25, 1.0), (0.5, 1.0), (0.85, 1.0), (1.0, 0.85), (1.0, 0.65), (1.0, 0.45), (1.0, 0.3), (0.6, 0.35), (0.3, 0.2)]
            .iter()
            .enumerate()
            .map(|(i, (s, v))| {
                let c = KitColor::from_rgb(hsv_to_rgb(hue, *s, *v));
                swatch(format!("kit-shade-{i}"), c, cx)
            })
            .collect();
        let hex_box = self.render_text_box(
            InputFieldId::TeamsNames(TnField::ColorHex),
            &state.hex,
            "#RRGGBB",
            false,
            cx,
        ).into_any_element();
        let [r, g, b] = current.rgb();
        div()
            .id("kit-color-popover")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(232.0))
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(rgb(0x2a2a31))
            .border_1()
            .border_color(rgb(0x44444c))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(div().flex().flex_wrap().gap(px(4.0)).children(presets))
            .child(div().flex().flex_wrap().gap(px(4.0)).children(hues))
            .child(div().flex().flex_wrap().gap(px(4.0)).children(shades))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(28.0))
                            .h(px(22.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(rgb(0x55555f))
                            .bg(gpui::Rgba { r, g, b, a: 1.0 }),
                    )
                    .child(div().flex_1().child(hex_box)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parsing_and_hue_round_trip() {
        assert_eq!(parse_hex("#FF0000").map(|c| c.to_hex()), Some(0xff0000));
        assert_eq!(parse_hex(" 0f0 ").map(|c| c.to_hex()), Some(0x00ff00));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(hex_label(KitColor::from_hex(0x1f5fbf)), "#1F5FBF");
        let blue = hsv_to_rgb(2.0 / 3.0, 1.0, 1.0);
        assert!((rgb_to_hue(blue) - 2.0 / 3.0).abs() < 1e-4);
    }
}
