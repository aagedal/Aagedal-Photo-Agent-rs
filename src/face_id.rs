//! UUID identity shared by faces, face groups, Known People and their samples.
//!
//! SwiftUI stores every face-related identity as a `UUID`, encoded by `JSONEncoder` as the
//! uppercase hyphenated string (`"4F1C…-…"`). `FaceId` keeps that exact spelling on disk so
//! `face_data.json` and the Known People library round-trip between the two apps.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FaceId(pub Uuid);

impl FaceId {
    /// The all-zero id. Never a real face, group or person; used as a "none" sentinel in a few
    /// UI paths that need a `Copy` placeholder.
    #[allow(dead_code)]
    pub const NIL: FaceId = FaceId(Uuid::nil());

    pub fn new() -> Self {
        FaceId(Uuid::new_v4())
    }

    pub fn parse(s: &str) -> Option<Self> {
        Uuid::parse_str(s.trim()).ok().map(FaceId)
    }

    pub fn is_nil(&self) -> bool {
        self.0.is_nil()
    }
}

impl fmt::Display for FaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Foundation's `uuidString` spelling.
        let mut buf = Uuid::encode_buffer();
        f.write_str(self.0.hyphenated().encode_upper(&mut buf))
    }
}

impl fmt::Debug for FaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FaceId({self})")
    }
}

impl FromStr for FaceId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s.trim()).map(FaceId)
    }
}

impl Serialize for FaceId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for FaceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        FaceId::from_str(&s).map_err(serde::de::Error::custom)
    }
}

/// Group (cluster) ids share the face id type, as in SwiftUI.
pub type GroupId = FaceId;
/// Known People person and sample ids.
pub type PersonId = FaceId;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_foundation_uuid_spelling() {
        let id = FaceId::parse("8292252f-1b5a-4c3e-9d7a-0123456789ab").unwrap();
        assert_eq!(id.to_string(), "8292252F-1B5A-4C3E-9D7A-0123456789AB");
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, "\"8292252F-1B5A-4C3E-9D7A-0123456789AB\"");
        let back: FaceId = serde_json::from_str(&json).unwrap();
        assert_eq!(back, id);
        assert_ne!(FaceId::new(), FaceId::new());
    }
}
