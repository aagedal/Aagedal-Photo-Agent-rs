//! Global Develop inspector layout preferences (Settings → Develop → Sliders).
//!
//! Ports SwiftUI `DevelopPanelSection` / `DevelopSlider` and the `SettingsViewModel` reorder
//! helpers (PRs #166–#168): users reorder the major Global Develop sections and hide optional
//! controls. Exposure, White Balance / Tint and Crop are deliberately absent from
//! [`DevelopSlider`], so neither persisted preferences nor UI code can ever hide them.
//!
//! Everything here is pure data + functions so the reorder / drop-slot logic is unit-tested
//! without GPUI.

use crate::edits::DevelopSection;
use std::collections::{BTreeSet, HashMap};

/// Major sections of the Global Develop inspector, in user-configurable order.
///
/// Intentionally separate from [`DevelopSection`] (the render-mute bypass groups): this enum
/// controls presentation order of complete sections, including always-visible Color and
/// Exposure. `From<DevelopPanelSection> for DevelopSection` relates the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DevelopPanelSection {
    Color,
    Exposure,
    Detail,
    ToneCurve,
    Hsl,
    Anonymizer,
    FilmEmulation,
}

impl DevelopPanelSection {
    pub const DEFAULT_ORDER: [Self; 7] = [
        Self::Color,
        Self::Exposure,
        Self::Detail,
        Self::ToneCurve,
        Self::Hsl,
        Self::Anonymizer,
        Self::FilmEmulation,
    ];

    /// Stable persisted identifier (matches the SwiftUI `rawValue`).
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Exposure => "exposure",
            Self::Detail => "detail",
            Self::ToneCurve => "toneCurve",
            Self::Hsl => "hsl",
            Self::Anonymizer => "anonymizer",
            Self::FilmEmulation => "filmEmulation",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Self> {
        Self::DEFAULT_ORDER
            .into_iter()
            .find(|section| section.raw_value() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Color => tr!("Color"),
            Self::Exposure => tr!("Exposure"),
            Self::Detail => tr!("Detail"),
            Self::ToneCurve => tr!("Tone Curve"),
            Self::Hsl => tr!("Hue / Saturation / Density"),
            Self::Anonymizer => tr!("Anonymizer"),
            Self::FilmEmulation => tr!("Film Emulation"),
        }
    }

    /// Optional controls belonging to this section in the Global Develop inspector.
    ///
    /// Keeping this mapping next to the section order lets Settings present ordering and
    /// visibility as one hierarchy instead of grouping the same controls a second way.
    pub fn optional_sliders(self) -> &'static [DevelopSlider] {
        use DevelopSlider as S;
        match self {
            Self::Color => &[S::Saturation, S::Vibrance, S::Density],
            Self::Exposure => &[S::Contrast, S::Highlights, S::Shadows, S::Whites, S::Blacks],
            Self::Detail => &[S::Sharpness, S::Clarity, S::Dehaze],
            Self::ToneCurve => &[S::ToneCurve],
            Self::Hsl => &[S::Hsl],
            Self::Anonymizer => &[S::Anonymizer],
            Self::FilmEmulation => &[
                S::FilmGrain,
                S::FilmGrainCoarseness,
                S::Halation,
                S::Bloom,
                S::Vignette,
                S::EdgeBlur,
            ],
        }
    }

    /// Controls that keep Color and Exposure present even when all of their optional controls
    /// are hidden. Crop is also always available, but lives outside this ordered section list.
    pub fn always_visible_control_names(self) -> &'static [&'static str] {
        match self {
            Self::Color => &["White Balance", "Tint"],
            Self::Exposure => &["Exposure"],
            Self::Detail | Self::ToneCurve | Self::Hsl | Self::Anonymizer | Self::FilmEmulation => {
                &[]
            }
        }
    }

    /// Settings rows expand when there is more than one control to list.
    pub fn is_expandable(self) -> bool {
        self.optional_sliders().len() > 1 || !self.always_visible_control_names().is_empty()
    }

    /// Preserves every valid stored section once, then appends newly-added or missing sections
    /// in their default relative order. Unknown values are ignored for forward/backward safety.
    pub fn decode_order<S: AsRef<str>>(raw_values: &[S]) -> Vec<Self> {
        let mut result: Vec<Self> = Vec::with_capacity(Self::DEFAULT_ORDER.len());
        for raw in raw_values {
            if let Some(section) = Self::from_raw_value(raw.as_ref())
                && !result.contains(&section)
            {
                result.push(section);
            }
        }
        for section in Self::DEFAULT_ORDER {
            if !result.contains(&section) {
                result.push(section);
            }
        }
        result
    }

    pub fn encode_order(order: &[Self]) -> Vec<String> {
        order.iter().map(|s| s.raw_value().to_string()).collect()
    }
}

/// Each panel section is bypassed by exactly one render-mute group.
impl From<DevelopPanelSection> for DevelopSection {
    fn from(section: DevelopPanelSection) -> Self {
        match section {
            DevelopPanelSection::Color => Self::Color,
            DevelopPanelSection::Exposure => Self::Exposure,
            DevelopPanelSection::Detail => Self::Detail,
            DevelopPanelSection::ToneCurve => Self::ToneCurve,
            DevelopPanelSection::Hsl => Self::Hsl,
            DevelopPanelSection::Anonymizer => Self::Anonymizer,
            DevelopPanelSection::FilmEmulation => Self::Film,
        }
    }
}

/// Optional Develop controls that users may hide. Exposure, White Balance / Tint and Crop are
/// intentionally absent, making it impossible for persisted preferences or UI code to hide them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DevelopSlider {
    Saturation,
    Vibrance,
    Density,
    Hsl,
    Contrast,
    Highlights,
    Shadows,
    Whites,
    Blacks,
    ToneCurve,
    Sharpness,
    Clarity,
    Dehaze,
    FilmGrain,
    FilmGrainCoarseness,
    Halation,
    Bloom,
    Vignette,
    EdgeBlur,
    Anonymizer,
}

impl DevelopSlider {
    pub const ALL: [Self; 20] = [
        Self::Saturation,
        Self::Vibrance,
        Self::Density,
        Self::Hsl,
        Self::Contrast,
        Self::Highlights,
        Self::Shadows,
        Self::Whites,
        Self::Blacks,
        Self::ToneCurve,
        Self::Sharpness,
        Self::Clarity,
        Self::Dehaze,
        Self::FilmGrain,
        Self::FilmGrainCoarseness,
        Self::Halation,
        Self::Bloom,
        Self::Vignette,
        Self::EdgeBlur,
        Self::Anonymizer,
    ];

    /// Stable persisted identifier (matches the SwiftUI `rawValue`).
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Saturation => "saturation",
            Self::Vibrance => "vibrance",
            Self::Density => "density",
            Self::Hsl => "hsl",
            Self::Contrast => "contrast",
            Self::Highlights => "highlights",
            Self::Shadows => "shadows",
            Self::Whites => "whites",
            Self::Blacks => "blacks",
            Self::ToneCurve => "toneCurve",
            Self::Sharpness => "sharpness",
            Self::Clarity => "clarity",
            Self::Dehaze => "dehaze",
            Self::FilmGrain => "filmGrain",
            Self::FilmGrainCoarseness => "filmGrainCoarseness",
            Self::Halation => "halation",
            Self::Bloom => "bloom",
            Self::Vignette => "vignette",
            Self::EdgeBlur => "edgeBlur",
            Self::Anonymizer => "anonymizer",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|slider| slider.raw_value() == raw)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Saturation => tr!("Saturation"),
            Self::Vibrance => tr!("Vibrance"),
            Self::Density => tr!("Density"),
            Self::Hsl => tr!("Hue / Saturation / Density"),
            Self::Contrast => tr!("Contrast"),
            Self::Highlights => tr!("Highlights"),
            Self::Shadows => tr!("Shadows"),
            Self::Whites => tr!("Whites"),
            Self::Blacks => tr!("Blacks"),
            Self::ToneCurve => tr!("Tone Curve"),
            Self::Sharpness => tr!("Sharpness"),
            Self::Clarity => tr!("Clarity"),
            Self::Dehaze => tr!("Dehaze"),
            Self::FilmGrain => tr!("Film Grain"),
            Self::FilmGrainCoarseness => tr!("Grain Size"),
            Self::Halation => tr!("Halation"),
            Self::Bloom => tr!("Bloom"),
            Self::Vignette => tr!("Vignette"),
            Self::EdgeBlur => tr!("Edge Blur"),
            Self::Anonymizer => tr!("Anonymizer"),
        }
    }

    /// Unknown identifiers (and duplicates) are dropped.
    pub fn decode_hidden<S: AsRef<str>>(raw_values: &[S]) -> BTreeSet<Self> {
        raw_values
            .iter()
            .filter_map(|raw| Self::from_raw_value(raw.as_ref()))
            .collect()
    }

    /// Sorted by identifier, like the SwiftUI preference (`map(\.rawValue).sorted()`).
    pub fn encode_hidden(hidden: &BTreeSet<Self>) -> Vec<String> {
        let mut out: Vec<String> = hidden.iter().map(|s| s.raw_value().to_string()).collect();
        out.sort();
        out
    }
}

/// User layout for the Global Develop inspector: section order + hidden optional controls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevelopControlsLayout {
    pub section_order: Vec<DevelopPanelSection>,
    pub hidden_sliders: BTreeSet<DevelopSlider>,
}

impl Default for DevelopControlsLayout {
    fn default() -> Self {
        Self {
            section_order: DevelopPanelSection::DEFAULT_ORDER.to_vec(),
            hidden_sliders: BTreeSet::new(),
        }
    }
}

impl DevelopControlsLayout {
    /// Robustly decodes the persisted `WorkspaceSettings` string lists.
    pub fn from_stored<S: AsRef<str>>(order: &[S], hidden: &[S]) -> Self {
        Self {
            section_order: DevelopPanelSection::decode_order(order),
            hidden_sliders: DevelopSlider::decode_hidden(hidden),
        }
    }

    pub fn stored_order(&self) -> Vec<String> {
        DevelopPanelSection::encode_order(&self.section_order)
    }

    pub fn stored_hidden(&self) -> Vec<String> {
        DevelopSlider::encode_hidden(&self.hidden_sliders)
    }

    pub fn is_slider_visible(&self, slider: DevelopSlider) -> bool {
        !self.hidden_sliders.contains(&slider)
    }

    pub fn set_slider_visible(&mut self, slider: DevelopSlider, visible: bool) {
        if visible {
            self.hidden_sliders.remove(&slider);
        } else {
            self.hidden_sliders.insert(slider);
        }
    }

    /// True when at least one of the section's optional controls is visible
    /// (SwiftUI `isDevelopPanelSectionVisible`; drives the Settings section checkbox).
    pub fn is_section_visible(&self, section: DevelopPanelSection) -> bool {
        section
            .optional_sliders()
            .iter()
            .any(|slider| !self.hidden_sliders.contains(slider))
    }

    pub fn set_section_visible(&mut self, section: DevelopPanelSection, visible: bool) {
        for slider in section.optional_sliders() {
            self.set_slider_visible(*slider, visible);
        }
    }

    /// Whether the Global inspector renders the section at all: Color and Exposure always
    /// render (their always-visible controls), other sections only while any optional control
    /// is visible.
    pub fn shows_section(&self, section: DevelopPanelSection) -> bool {
        !section.always_visible_control_names().is_empty() || self.is_section_visible(section)
    }

    pub fn is_default_order(&self) -> bool {
        self.section_order == DevelopPanelSection::DEFAULT_ORDER
    }

    pub fn reset_order(&mut self) {
        self.section_order = DevelopPanelSection::DEFAULT_ORDER.to_vec();
    }

    pub fn show_all(&mut self) {
        self.hidden_sliders.clear();
    }

    /// Up/down move buttons (`moveDevelopSection(_:by:)`), clamped to the list bounds.
    pub fn move_section_by(&mut self, section: DevelopPanelSection, offset: isize) {
        let Some(source) = self.section_order.iter().position(|s| *s == section) else {
            return;
        };
        let last = self.section_order.len().saturating_sub(1) as isize;
        let destination = (source as isize + offset).clamp(0, last) as usize;
        let target = self.section_order[destination];
        self.section_order = if destination < source {
            section_order_moving_before(&self.section_order, section, target)
        } else {
            section_order_moving_after(&self.section_order, section, target)
        };
    }

    pub fn move_section_to_insertion_index(
        &mut self,
        section: DevelopPanelSection,
        insertion_index: usize,
    ) {
        self.section_order =
            section_order_moving_to_insertion_index(&self.section_order, section, insertion_index);
    }
}

/// Moves `section` immediately before `target` (no-op when either is missing or equal).
pub fn section_order_moving_before(
    order: &[DevelopPanelSection],
    section: DevelopPanelSection,
    target: DevelopPanelSection,
) -> Vec<DevelopPanelSection> {
    section_order_moving_relative(order, section, target, 0)
}

/// Moves `section` immediately after `target` (no-op when either is missing or equal).
pub fn section_order_moving_after(
    order: &[DevelopPanelSection],
    section: DevelopPanelSection,
    target: DevelopPanelSection,
) -> Vec<DevelopPanelSection> {
    section_order_moving_relative(order, section, target, 1)
}

fn section_order_moving_relative(
    order: &[DevelopPanelSection],
    section: DevelopPanelSection,
    target: DevelopPanelSection,
    after: usize,
) -> Vec<DevelopPanelSection> {
    if section == target || !order.contains(&target) {
        return order.to_vec();
    }
    let Some(source) = order.iter().position(|s| *s == section) else {
        return order.to_vec();
    };
    let mut result = order.to_vec();
    result.remove(source);
    let Some(destination) = result.iter().position(|s| *s == target) else {
        return order.to_vec();
    };
    result.insert(destination + after, section);
    result
}

/// Maps a divider slot (`0..=order.len()`) to the reordered array. Slots directly above or
/// below the moved section are no-ops.
pub fn section_order_moving_to_insertion_index(
    order: &[DevelopPanelSection],
    section: DevelopPanelSection,
    insertion_index: usize,
) -> Vec<DevelopPanelSection> {
    let Some(source) = order.iter().position(|s| *s == section) else {
        return order.to_vec();
    };
    let clamped = insertion_index.min(order.len());
    if clamped == source || clamped == source + 1 {
        return order.to_vec();
    }
    let mut result = order.to_vec();
    result.remove(source);
    let destination = if source < clamped {
        clamped - 1
    } else {
        clamped
    };
    result.insert(destination, section);
    result
}

/// Vertical extent of a measured Settings reorder row (any consistent coordinate space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowFrame {
    pub min_y: f32,
    pub height: f32,
}

impl RowFrame {
    pub fn mid_y(self) -> f32 {
        self.min_y + self.height / 2.0
    }
}

/// Maps a cursor Y coordinate in the continuous reorder list to the target insertion slot
/// (`0..=ordered_sections.len()`), centered on each divider between rows so aiming at the line
/// between two sections lands squarely in the middle of that slot's drop zone.
/// Returns `None` for no-op slots directly adjacent to the dragged section's current position
/// (SwiftUI `developSectionDropInsertionIndex`, PR #167).
pub fn develop_section_drop_insertion_index(
    y: f32,
    row_frames: &HashMap<DevelopPanelSection, RowFrame>,
    ordered_sections: &[DevelopPanelSection],
    dragging_section: Option<DevelopPanelSection>,
) -> Option<usize> {
    if ordered_sections.is_empty() {
        return None;
    }
    let measured: Vec<(usize, RowFrame)> = ordered_sections
        .iter()
        .enumerate()
        .filter_map(|(index, section)| {
            row_frames
                .get(section)
                .filter(|frame| frame.height > 0.0)
                .map(|frame| (index, *frame))
        })
        .collect();
    if measured.is_empty() {
        return None;
    }

    let slot = measured
        .iter()
        .find(|(_, frame)| y < frame.mid_y())
        .map(|(index, _)| *index)
        .unwrap_or(ordered_sections.len());

    if let Some(dragging) = dragging_section
        && let Some(source) = ordered_sections.iter().position(|s| *s == dragging)
        && (slot == source || slot == source + 1)
    {
        return None;
    }
    Some(slot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use DevelopPanelSection::*;

    #[test]
    fn decode_order_drops_unknown_and_duplicates_and_appends_missing_sections() {
        assert_eq!(
            DevelopPanelSection::decode_order::<&str>(&[]),
            DevelopPanelSection::DEFAULT_ORDER.to_vec()
        );
        assert_eq!(
            DevelopPanelSection::decode_order(&[
                "filmEmulation",
                "bogus",
                "exposure",
                "filmEmulation",
                "hsl",
            ]),
            vec![
                FilmEmulation,
                Exposure,
                Hsl,
                Color,
                Detail,
                ToneCurve,
                Anonymizer
            ]
        );
        let layout = DevelopControlsLayout::from_stored(
            &["toneCurve".to_string(), "color".to_string()],
            &[
                "halation".to_string(),
                "exposure".to_string(),
                "tint".to_string(),
                "halation".to_string(),
                "contrast".to_string(),
            ],
        );
        assert_eq!(layout.section_order[..2], [ToneCurve, Color]);
        assert_eq!(
            layout.section_order.len(),
            DevelopPanelSection::DEFAULT_ORDER.len()
        );
        // Exposure / White Balance / Tint are not hideable, so unknown identifiers are dropped.
        assert_eq!(
            layout.hidden_sliders.iter().copied().collect::<Vec<_>>(),
            vec![DevelopSlider::Contrast, DevelopSlider::Halation]
        );
        assert_eq!(layout.stored_hidden(), vec!["contrast", "halation"]);
        let round_trip =
            DevelopControlsLayout::from_stored(&layout.stored_order(), &layout.stored_hidden());
        assert_eq!(round_trip, layout);
    }

    #[test]
    fn section_slider_mapping_covers_every_optional_control_once() {
        let mut seen = BTreeSet::new();
        for section in DevelopPanelSection::DEFAULT_ORDER {
            for slider in section.optional_sliders() {
                assert!(seen.insert(*slider), "{slider:?} mapped twice");
            }
        }
        assert_eq!(seen.len(), DevelopSlider::ALL.len());
        assert!(Color.is_expandable() && Exposure.is_expandable() && Detail.is_expandable());
        assert!(!ToneCurve.is_expandable() && !Hsl.is_expandable() && !Anonymizer.is_expandable());
        assert_eq!(DevelopSection::from(FilmEmulation), DevelopSection::Film);
        assert_eq!(DevelopSection::from(Hsl), DevelopSection::Hsl);
    }

    #[test]
    fn section_visibility_keeps_color_and_exposure_in_the_inspector() {
        let mut layout = DevelopControlsLayout::default();
        for section in DevelopPanelSection::DEFAULT_ORDER {
            layout.set_section_visible(section, false);
        }
        assert!(!layout.is_section_visible(Color));
        assert!(layout.shows_section(Color));
        assert!(layout.shows_section(Exposure));
        assert!(!layout.shows_section(Detail));
        assert!(!layout.shows_section(FilmEmulation));

        layout.set_slider_visible(DevelopSlider::Bloom, true);
        assert!(layout.shows_section(FilmEmulation));
        assert!(layout.is_section_visible(FilmEmulation));
        assert!(!layout.is_slider_visible(DevelopSlider::Halation));

        layout.show_all();
        assert!(layout.hidden_sliders.is_empty());
    }

    #[test]
    fn move_buttons_clamp_and_reset_restores_default_order() {
        let mut layout = DevelopControlsLayout::default();
        layout.move_section_by(Color, -1);
        assert!(layout.is_default_order());
        layout.move_section_by(Color, 1);
        assert_eq!(layout.section_order[..2], [Exposure, Color]);
        layout.move_section_by(FilmEmulation, 10);
        assert_eq!(*layout.section_order.last().unwrap(), FilmEmulation);
        layout.move_section_by(FilmEmulation, -10);
        assert_eq!(layout.section_order[0], FilmEmulation);
        layout.reset_order();
        assert!(layout.is_default_order());
    }

    /// Mirrors SwiftUI `SettingsSearchTests.developSectionDragReorder`.
    #[test]
    fn develop_section_drag_reordering_moves_items_cleanly_before_and_after_targets() {
        let initial = [Color, Exposure, Detail, ToneCurve, FilmEmulation];
        // Dragging downward before a later section places it immediately before that target.
        assert_eq!(
            section_order_moving_before(&initial, Color, ToneCurve),
            vec![Exposure, Detail, Color, ToneCurve, FilmEmulation]
        );
        // Dragging upward after an earlier section places it immediately after that target.
        assert_eq!(
            section_order_moving_after(&initial, FilmEmulation, Color),
            vec![Color, FilmEmulation, Exposure, Detail, ToneCurve]
        );
        // Moving onto self is a no-op.
        assert_eq!(
            section_order_moving_before(&initial, Detail, Detail),
            initial.to_vec()
        );

        // Insertion-index moves map divider slots directly to the reordered array.
        assert_eq!(
            section_order_moving_to_insertion_index(&initial, Color, 3),
            vec![Exposure, Detail, Color, ToneCurve, FilmEmulation]
        );
        assert_eq!(
            section_order_moving_to_insertion_index(&initial, FilmEmulation, 1),
            vec![Color, FilmEmulation, Exposure, Detail, ToneCurve]
        );
        assert_eq!(
            section_order_moving_to_insertion_index(&initial, FilmEmulation, 0),
            vec![FilmEmulation, Color, Exposure, Detail, ToneCurve]
        );
        assert_eq!(
            section_order_moving_to_insertion_index(&initial, Color, initial.len()),
            vec![Exposure, Detail, ToneCurve, FilmEmulation, Color]
        );
        // Slots directly above or below the dragged section are no-ops.
        assert_eq!(
            section_order_moving_to_insertion_index(&initial, Detail, 2),
            initial.to_vec()
        );
        assert_eq!(
            section_order_moving_to_insertion_index(&initial, Detail, 3),
            initial.to_vec()
        );
    }

    #[test]
    fn workspace_settings_persist_layout_and_tolerate_unknown_values() {
        use crate::templates::WorkspaceSettings;

        // Missing keys (older settings.json) fall back to the default layout.
        let legacy: WorkspaceSettings = serde_json::from_str(r#"{"thumb_fill": true}"#).unwrap();
        assert_eq!(
            DevelopControlsLayout::from_stored(
                &legacy.develop_section_order,
                &legacy.hidden_develop_sliders
            ),
            DevelopControlsLayout::default()
        );

        // Unknown / future identifiers never fail the whole settings file.
        let stored: WorkspaceSettings = serde_json::from_str(
            r#"{"develop_section_order": ["hsl", "futureSection", "color", "hsl"],
                "hidden_develop_sliders": ["bloom", "exposure", "futureSlider"]}"#,
        )
        .unwrap();
        let layout = DevelopControlsLayout::from_stored(
            &stored.develop_section_order,
            &stored.hidden_develop_sliders,
        );
        assert_eq!(layout.section_order[..2], [Hsl, Color]);
        assert_eq!(
            layout.section_order.len(),
            DevelopPanelSection::DEFAULT_ORDER.len()
        );
        assert_eq!(layout.stored_hidden(), vec!["bloom"]);

        let round_trip = WorkspaceSettings {
            develop_section_order: layout.stored_order(),
            hidden_develop_sliders: layout.stored_hidden(),
            ..WorkspaceSettings::default()
        };
        let json = serde_json::to_string(&round_trip).unwrap();
        let parsed: WorkspaceSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            DevelopControlsLayout::from_stored(
                &parsed.develop_section_order,
                &parsed.hidden_develop_sliders
            ),
            layout
        );
    }

    fn frames(rows: &[(DevelopPanelSection, f32, f32)]) -> HashMap<DevelopPanelSection, RowFrame> {
        rows.iter()
            .map(|(section, min_y, height)| {
                (
                    *section,
                    RowFrame {
                        min_y: *min_y,
                        height: *height,
                    },
                )
            })
            .collect()
    }

    /// Mirrors SwiftUI `SettingsSearchTests.developSectionDropResolverDividerTargeting`.
    #[test]
    fn develop_section_drop_resolver_centers_each_slot_on_the_divider_between_rows() {
        let sections = [Color, Exposure, Detail, ToneCurve];
        // 4 rows of height 34 with 1pt dividers at y=34.5, 69.5, 104.5.
        let rows = frames(&[
            (Color, 0.0, 34.0),       // midY = 17
            (Exposure, 35.0, 34.0),   // midY = 52
            (Detail, 70.0, 34.0),     // midY = 87
            (ToneCurve, 105.0, 34.0), // midY = 122
        ]);

        // Dragging Tone Curve upward onto the divider between Color and Exposure (y=34.5),
        // as well as the bottom half of Color (y=20) and top half of Exposure (y=48), all
        // resolve to slot 1.
        for y in [20.0, 34.0, 34.5, 35.0, 48.0] {
            assert_eq!(
                develop_section_drop_insertion_index(y, &rows, &sections, Some(ToneCurve)),
                Some(1),
                "y = {y}"
            );
        }
        // Top half of first row targets slot 0.
        assert_eq!(
            develop_section_drop_insertion_index(10.0, &rows, &sections, Some(ToneCurve)),
            Some(0)
        );
        // Dragging Color downward onto the divider between Exposure and Detail targets slot 2.
        assert_eq!(
            develop_section_drop_insertion_index(69.5, &rows, &sections, Some(Color)),
            Some(2)
        );
        // Bottom half of last row targets slot 4 (end of list).
        assert_eq!(
            develop_section_drop_insertion_index(130.0, &rows, &sections, Some(Color)),
            Some(4)
        );
        // Adjacent no-op slots (above/below dragged section) return None.
        assert_eq!(
            develop_section_drop_insertion_index(34.5, &rows, &sections, Some(Color)),
            None
        );
        assert_eq!(
            develop_section_drop_insertion_index(104.5, &rows, &sections, Some(ToneCurve)),
            None
        );

        // Expanded tall row still targets dividers cleanly above and below it.
        let expanded = frames(&[
            (Color, 0.0, 34.0),       // midY = 17
            (Exposure, 35.0, 160.0),  // midY = 115
            (Detail, 196.0, 34.0),    // midY = 213
            (ToneCurve, 231.0, 34.0), // midY = 248
        ]);
        assert_eq!(
            develop_section_drop_insertion_index(34.5, &expanded, &sections, Some(ToneCurve)),
            Some(1)
        );
        assert_eq!(
            develop_section_drop_insertion_index(195.5, &expanded, &sections, Some(ToneCurve)),
            Some(2)
        );

        // Nothing measured yet (first frame) → no target.
        assert_eq!(
            develop_section_drop_insertion_index(10.0, &HashMap::new(), &sections, Some(Color)),
            None
        );
    }
}
