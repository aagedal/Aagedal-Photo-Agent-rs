//! The "saved by a newer version of Photo Agent" error, in SwiftUI's words
//! (`EditorialJSONSchemaError.newerSchemaRequiresReadOnly`).
//!
//! Stores raise it when a document's schema is newer than this build can write. Callers and
//! tests check the kind with [`NewerFormatError::is`], never the message, which is translated.

use std::fmt;

/// A document saved by a newer app version, which this build only opens read-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewerFormatError {
    /// The document's stable English name ("deadline profile"), translated only for display.
    /// Empty for a store that doesn't name its document.
    pub document: &'static str,
    /// The schema version found in the file.
    pub found: i64,
}

impl NewerFormatError {
    pub fn new(document: &'static str, found: i64) -> Self {
        Self { document, found }
    }

    /// Whether `err` is, or was caused by, a newer-format error.
    #[cfg_attr(not(test), allow(dead_code))] // Checked by the stores' tests.
    pub fn is(err: &anyhow::Error) -> bool {
        err.chain().any(|e| e.is::<Self>())
    }
}

/// SwiftUI's `localizedDocumentName`, plus the Rust store libraries.
fn localized_document_name(name: &str) -> &str {
    match name {
        "batch rename recipe" => crate::tr!("batch rename recipe"),
        "deadline profile" => crate::tr!("deadline profile"),
        "delivery plan" => crate::tr!("delivery plan"),
        "delivery receipt" => crate::tr!("delivery receipt"),
        "delivery upload checkpoint" => crate::tr!("delivery upload checkpoint"),
        "develop template bundle" => crate::tr!("develop template bundle"),
        "metadata sidecar" => crate::tr!("metadata sidecar"),
        "metadata template" => crate::tr!("metadata template"),
        "metadata validation profile" => crate::tr!("metadata validation profile"),
        "template bundle" => crate::tr!("template bundle"),
        "deadline profile library" => crate::tr!("deadline profile library"),
        "delivery receipt library" => crate::tr!("delivery receipt library"),
        "rename recipe library" => crate::tr!("rename recipe library"),
        other => other,
    }
}

impl fmt::Display for NewerFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.document.is_empty() {
            return f.write_str(&crate::tr!(
                "This file was saved by a newer version of Photo Agent (format %lld). Update Photo Agent to change it.",
                self.found
            ));
        }
        f.write_str(&crate::tr!(
            "The %@ was saved by a newer version of Photo Agent (format %lld). Update Photo Agent to change it.",
            localized_document_name(self.document),
            self.found
        ))
    }
}

impl std::error::Error for NewerFormatError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_like_swiftui_and_is_detected_through_context() {
        let err = NewerFormatError::new("deadline profile", 3);
        assert_eq!(
            err.to_string(),
            "The deadline profile was saved by a newer version of Photo Agent (format 3). Update Photo Agent to change it."
        );
        let wrapped = anyhow::Error::new(err).context("load profiles");
        assert!(NewerFormatError::is(&wrapped));
        assert!(!NewerFormatError::is(&anyhow::anyhow!("something else")));
    }
}
