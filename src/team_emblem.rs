//! A team's flag-like emblem (SwiftUI `TeamEmblem`, Models/TeamEmblem.swift @ ebe7aff1): one of
//! twelve layouts in up to three colours, enough to draw most national flags and many club
//! colours without storing images. Shown wherever the team is listed, in place of the plain
//! kit-colour dot; the kit colours stay what shirt matching uses.
//!
//! Serialised as SwiftUI writes it inside a team file: `{"colors": [{r,g,b}…], "layout": "…"}`.
//! A layout this build doesn't know (a newer SwiftUI) round-trips unchanged and draws as solid;
//! unknown keys round-trip in `extra`.

use crate::teams::KitColor;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// SwiftUI `TeamEmblem.Layout`, serialised with its raw values.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EmblemLayout {
    Solid,
    HorizontalBicolor,
    VerticalBicolor,
    HorizontalTriband,
    /// Three horizontal bands with the middle one twice as tall, as on Spain's flag.
    HorizontalTribandWideCenter,
    VerticalTriband,
    NordicCross,
    /// A Nordic cross with a border around it, as on Norway's or Iceland's flag.
    BorderedNordicCross,
    Cross,
    Saltire,
    Disc,
    Diagonal,
    /// A raw value from a newer app, kept so a rewrite doesn't lose it. Drawn as solid.
    Unknown(String),
}

impl EmblemLayout {
    /// Every known layout, in SwiftUI's `allCases` order.
    pub const ALL: [EmblemLayout; 12] = [
        Self::Solid,
        Self::HorizontalBicolor,
        Self::VerticalBicolor,
        Self::HorizontalTriband,
        Self::HorizontalTribandWideCenter,
        Self::VerticalTriband,
        Self::NordicCross,
        Self::BorderedNordicCross,
        Self::Cross,
        Self::Saltire,
        Self::Disc,
        Self::Diagonal,
    ];

    pub fn raw_value(&self) -> &str {
        match self {
            Self::Solid => "solid",
            Self::HorizontalBicolor => "horizontalBicolor",
            Self::VerticalBicolor => "verticalBicolor",
            Self::HorizontalTriband => "horizontalTriband",
            Self::HorizontalTribandWideCenter => "horizontalTribandWideCenter",
            Self::VerticalTriband => "verticalTriband",
            Self::NordicCross => "nordicCross",
            Self::BorderedNordicCross => "borderedNordicCross",
            Self::Cross => "cross",
            Self::Saltire => "saltire",
            Self::Disc => "disc",
            Self::Diagonal => "diagonal",
            Self::Unknown(raw) => raw,
        }
    }

    /// A known layout for a raw value (`None` for anything else, as SwiftUI's `init(rawValue:)`).
    pub fn from_raw_value(raw: &str) -> Option<Self> {
        Self::ALL.iter().find(|l| l.raw_value() == raw).cloned()
    }

    /// SwiftUI `displayName` in English (translate with `tr()` where shown).
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Solid | Self::Unknown(_) => "Solid",
            Self::HorizontalBicolor => "Two bands",
            Self::VerticalBicolor => "Two vertical bands",
            Self::HorizontalTriband => "Three bands",
            Self::HorizontalTribandWideCenter => "Three bands, wide middle",
            Self::VerticalTriband => "Three vertical bands",
            Self::NordicCross => "Nordic cross",
            Self::BorderedNordicCross => "Nordic cross with border",
            Self::Cross => "Cross",
            Self::Saltire => "Diagonal cross",
            Self::Disc => "Disc",
            Self::Diagonal => "Diagonal split",
        }
    }

    /// What each colour paints, in order (English; translate with `tr()` where shown). Their
    /// count is how many colours the layout uses.
    pub fn color_roles(&self) -> &'static [&'static str] {
        match self {
            Self::Solid | Self::Unknown(_) => &["Colour"],
            Self::HorizontalBicolor => &["Top", "Bottom"],
            Self::VerticalBicolor => &["Left", "Right"],
            Self::HorizontalTriband | Self::HorizontalTribandWideCenter => &["Top", "Middle", "Bottom"],
            Self::VerticalTriband => &["Left", "Middle", "Right"],
            Self::NordicCross | Self::Cross | Self::Saltire => &["Field", "Cross"],
            Self::BorderedNordicCross => &["Field", "Border", "Cross"],
            Self::Disc => &["Field", "Disc"],
            Self::Diagonal => &["Upper", "Lower"],
        }
    }

    pub fn color_count(&self) -> usize {
        self.color_roles().len()
    }
}

impl Serialize for EmblemLayout {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.raw_value())
    }
}

impl<'de> Deserialize<'de> for EmblemLayout {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        Ok(Self::from_raw_value(&raw).unwrap_or(Self::Unknown(raw)))
    }
}

/// One coloured shape of an emblem, in a unit square (x right, y down) stretched to the
/// emblem's frame (SwiftUI `TeamEmblem.Shape`). Pure geometry, so drawing and tests share it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EmblemShape {
    Rect { x: f64, y: f64, width: f64, height: f64 },
    /// A triangle covering the upper-left half, from the top-right to the bottom-left corner.
    UpperLeftTriangle,
    /// Both diagonals, as bands `thickness` wide (relative to the height).
    Saltire { thickness: f64 },
    /// A centred disc whose diameter is `diameter` times the height.
    Disc { diameter: f64 },
}

/// SwiftUI `TeamEmblem`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamEmblem {
    pub layout: EmblemLayout,
    /// The layout's colours in `color_roles` order. Missing ones repeat the last, extras are
    /// ignored when drawing.
    pub colors: Vec<KitColor>,
    /// Keys this build doesn't model, preserved on rewrite.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl TeamEmblem {
    pub const MAX_COLORS: usize = 3;

    /// SwiftUI `init(layout:colors:)`: keeps at most three colours.
    pub fn new(layout: EmblemLayout, colors: Vec<KitColor>) -> Self {
        let mut colors = colors;
        colors.truncate(Self::MAX_COLORS);
        Self { layout, colors, extra: Default::default() }
    }

    /// The colour for each of the layout's roles (SwiftUI `resolvedColors`).
    pub fn resolved_colors(&self) -> Vec<KitColor> {
        let fallback = self.colors.last().copied().unwrap_or(KitColor::new(0.5, 0.5, 0.5));
        (0..self.layout.color_count())
            .map(|i| self.colors.get(i).copied().unwrap_or(fallback))
            .collect()
    }

    /// The shapes to paint in order, each with the index of its colour (SwiftUI `shapes`).
    pub fn shapes(&self) -> Vec<(EmblemShape, usize)> {
        let rect = |x: f64, y: f64, width: f64, height: f64| EmblemShape::Rect { x, y, width, height };
        let full = rect(0.0, 0.0, 1.0, 1.0);
        match self.layout {
            EmblemLayout::Solid | EmblemLayout::Unknown(_) => vec![(full, 0)],
            EmblemLayout::HorizontalBicolor => vec![(full, 1), (rect(0.0, 0.0, 1.0, 0.5), 0)],
            EmblemLayout::VerticalBicolor => vec![(full, 1), (rect(0.0, 0.0, 0.5, 1.0), 0)],
            EmblemLayout::HorizontalTriband => vec![
                (full, 2),
                (rect(0.0, 0.0, 1.0, 2.0 / 3.0), 1),
                (rect(0.0, 0.0, 1.0, 1.0 / 3.0), 0),
            ],
            EmblemLayout::HorizontalTribandWideCenter => vec![
                (full, 2),
                (rect(0.0, 0.0, 1.0, 0.75), 1),
                (rect(0.0, 0.0, 1.0, 0.25), 0),
            ],
            EmblemLayout::VerticalTriband => vec![
                (full, 2),
                (rect(0.0, 0.0, 2.0 / 3.0, 1.0), 1),
                (rect(0.0, 0.0, 1.0 / 3.0, 1.0), 0),
            ],
            // Denmark's proportions: the upright sits left of centre.
            EmblemLayout::NordicCross => vec![
                (full, 0),
                (rect(12.0 / 37.0, 0.0, 4.0 / 37.0, 1.0), 1),
                (rect(0.0, 12.0 / 28.0, 1.0, 4.0 / 28.0), 1),
            ],
            // Norway's proportions (22 × 16).
            EmblemLayout::BorderedNordicCross => vec![
                (full, 0),
                (rect(6.0 / 22.0, 0.0, 4.0 / 22.0, 1.0), 1),
                (rect(0.0, 6.0 / 16.0, 1.0, 4.0 / 16.0), 1),
                (rect(7.0 / 22.0, 0.0, 2.0 / 22.0, 1.0), 2),
                (rect(0.0, 7.0 / 16.0, 1.0, 2.0 / 16.0), 2),
            ],
            EmblemLayout::Cross => vec![
                (full, 0),
                (rect(0.5 - 0.2 / 3.0, 0.0, 0.4 / 3.0, 1.0), 1),
                (rect(0.0, 0.4, 1.0, 0.2), 1),
            ],
            EmblemLayout::Saltire => vec![(full, 0), (EmblemShape::Saltire { thickness: 0.2 }, 1)],
            EmblemLayout::Disc => vec![(full, 0), (EmblemShape::Disc { diameter: 0.6 }, 1)],
            EmblemLayout::Diagonal => vec![(full, 1), (EmblemShape::UpperLeftTriangle, 0)],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decodes_and_encodes_swiftui_shape() {
        let v = json!({"layout": "borderedNordicCross", "colors": [
            {"r": 0.73, "g": 0.05, "b": 0.18}, {"r": 1, "g": 1, "b": 1}, {"r": 0, "g": 0.125, "b": 0.357}
        ]});
        let e: TeamEmblem = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(e.layout, EmblemLayout::BorderedNordicCross);
        assert_eq!(e.colors.len(), 3);
        assert_eq!(serde_json::to_value(&e).unwrap(), v);
    }

    #[test]
    fn unknown_layout_and_keys_round_trip() {
        let v = json!({"layout": "hexagon", "colors": [{"r": 1, "g": 0, "b": 0}], "stripes": 3});
        let e: TeamEmblem = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(e.layout, EmblemLayout::Unknown("hexagon".into()));
        assert_eq!(e.shapes().len(), 1);
        assert_eq!(serde_json::to_value(&e).unwrap(), v);
    }

    #[test]
    fn missing_colours_repeat_the_last() {
        let e = TeamEmblem::new(
            EmblemLayout::HorizontalTribandWideCenter,
            vec![KitColor::from_hex(0xAA151B), KitColor::from_hex(0xF1BF00)],
        );
        let resolved = e.resolved_colors();
        assert_eq!(resolved.len(), 3);
        assert_eq!(resolved[2], resolved[1]);
        let none = TeamEmblem::new(EmblemLayout::Disc, vec![]);
        assert_eq!(none.resolved_colors(), vec![KitColor::new(0.5, 0.5, 0.5); 2]);
        assert_eq!(TeamEmblem::new(EmblemLayout::Solid, vec![KitColor::default(); 5]).colors.len(), 3);
    }

    #[test]
    fn every_layout_uses_its_colours() {
        for layout in EmblemLayout::ALL {
            assert_eq!(EmblemLayout::from_raw_value(layout.raw_value()), Some(layout.clone()));
            let e = TeamEmblem::new(layout.clone(), vec![]);
            let max = e.shapes().iter().map(|(_, i)| *i).max().unwrap();
            assert_eq!(max + 1, layout.color_count(), "{layout:?}");
        }
    }
}
