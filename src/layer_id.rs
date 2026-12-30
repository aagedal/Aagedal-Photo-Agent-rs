//! UUID identity for Develop layers (masks and watermarks).
//!
//! SwiftUI identifies every mask (`MaskAdjustment.id`) and watermark layer
//! (`WatermarkLayer.id`) by a `UUID`. It writes them into XMP as `crs:CorrectionSyncID`
//! (32 hex digits, no dashes), `aaphoto:WatermarkLayers/ID` and `aaphoto:LayerOrder`
//! tokens (`mask:<UUID>`, `watermark:<UUID>`). `LayerId` keeps that UUID so a layer keeps
//! its identity across a SwiftUI ↔ Rust round trip.
//!
//! Older Rust builds used small integers (`1`, `2`, …) in `apa:LayersJson`; those still
//! deserialize and map to a stable UUID derived from the number, so links between layers
//! (`linked_mask_id`) survive the migration.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LayerId(pub Uuid);

impl Default for LayerId {
    fn default() -> Self {
        LayerId::legacy(1)
    }
}

impl LayerId {
    pub fn new() -> Self {
        LayerId(Uuid::new_v4())
    }

    /// The stable id an old integer Rust layer id migrates to.
    pub fn legacy(n: u64) -> Self {
        Self::from_seed(&format!("rust-layer:{n}"))
    }

    /// A stable name-based id for `seed` (e.g. a correction without a sync id).
    pub fn from_seed(seed: &str) -> Self {
        let digest = crate::ingest::sha256_bytes(seed.as_bytes());
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        bytes[6] = (bytes[6] & 0x0F) | 0x50;
        bytes[8] = (bytes[8] & 0x3F) | 0x80;
        LayerId(Uuid::from_bytes(bytes))
    }

    /// Parses a hyphenated UUID or SwiftUI's 32-hex `CorrectionSyncID` spelling.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Ok(u) = Uuid::parse_str(s) {
            return Some(LayerId(u));
        }
        s.parse::<u64>().ok().map(LayerId::legacy)
    }

    /// `crs:CorrectionSyncID` spelling: uppercase hex without dashes.
    pub fn sync_id(&self) -> String {
        let mut buf = Uuid::encode_buffer();
        self.0.simple().encode_upper(&mut buf).to_string()
    }
}

impl fmt::Display for LayerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut buf = Uuid::encode_buffer();
        f.write_str(self.0.hyphenated().encode_upper(&mut buf))
    }
}

impl fmt::Debug for LayerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LayerId({self})")
    }
}

impl Serialize for LayerId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for LayerId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Num(u64),
            Text(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Num(n) => Ok(LayerId::legacy(n)),
            Raw::Text(s) => LayerId::parse(&s)
                .ok_or_else(|| serde::de::Error::custom(format!("invalid layer id {s:?}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_integers_migrate_stably() {
        let a: LayerId = serde_json::from_str("3").unwrap();
        let b: LayerId = serde_json::from_str("\"3\"").unwrap();
        assert_eq!(a, LayerId::legacy(3));
        assert_eq!(a, b);
        assert_ne!(LayerId::legacy(3), LayerId::legacy(4));
    }

    #[test]
    fn swift_spellings_round_trip() {
        let id = LayerId::parse("102306e7aa3b4c1d9e2f001122334455").unwrap();
        assert_eq!(id.to_string(), "102306E7-AA3B-4C1D-9E2F-001122334455");
        assert_eq!(id.sync_id(), "102306E7AA3B4C1D9E2F001122334455");
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, "\"102306E7-AA3B-4C1D-9E2F-001122334455\"");
        assert_eq!(serde_json::from_str::<LayerId>(&json).unwrap(), id);
    }
}
