//! SwiftUI's `TemplateApplyMode`: how a template picked in the template palette merges with a
//! photo's metadata. Return replaces, Option-Return fills only empty fields, Shift-Return appends.
//!
//! Rust templates already skip empty template fields and carry per-field modes for Headline and
//! Description. A palette mode is therefore applied by adjusting the template for each photo
//! before the normal apply. Variable resolution and provenance are unchanged.

use crate::metadata::{ColorLabel, CreatorContactInfo, DigitalSourceType, LocationInfo, PhotoMetadata};
use crate::templates::{FieldApplyMode, MetadataTemplate};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TemplateApplyMode {
    /// The template's own field modes (Return).
    #[default]
    Replace,
    /// Template values land only where the photo's field is empty (Option-Return).
    FillEmpty,
    /// Text and lists are added after what the photo already has (Shift-Return).
    Append,
}

impl TemplateApplyMode {
    /// SwiftUI `TemplateApplyMode.from(modifiers:)`: Shift wins over Option.
    pub fn from_modifiers(shift: bool, option: bool) -> Self {
        if shift {
            Self::Append
        } else if option {
            Self::FillEmpty
        } else {
            Self::Replace
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Replace => "Replace",
            Self::FillEmpty => "Fill Empty Fields",
            Self::Append => "Append",
        }
    }

    /// The template to apply to a photo whose metadata is currently `target`.
    pub fn template_for(self, template: &MetadataTemplate, target: &PhotoMetadata) -> MetadataTemplate {
        let mut tpl = template.clone();
        match self {
            Self::Replace => {}
            Self::Append => {
                tpl.headline_mode = FieldApplyMode::Append;
                tpl.description_mode = FieldApplyMode::Append;
                tpl.append_keywords = true;
                tpl.append_persons = true;
                if !tpl.creators.is_empty() {
                    let mut creators = target.creators.clone();
                    for creator in &template.creators {
                        if !creators.iter().any(|c| c == creator) {
                            creators.push(creator.clone());
                        }
                    }
                    tpl.creators = creators;
                }
            }
            Self::FillEmpty => {
                tpl.headline_mode = FieldApplyMode::SkipIfEmpty;
                tpl.description_mode = FieldApplyMode::SkipIfEmpty;
                if !target.keywords.is_empty() {
                    tpl.keywords.clear();
                }
                if !target.person_shown.is_empty() {
                    tpl.person_shown.clear();
                }
                if target.creators.iter().any(|c| !c.trim().is_empty()) {
                    tpl.creators.clear();
                }
                for (dst, have) in [
                    (&mut tpl.copyright, &target.copyright),
                    (&mut tpl.rights_usage_terms, &target.rights_usage_terms),
                    (&mut tpl.credit, &target.credit),
                    (&mut tpl.source, &target.source),
                    (&mut tpl.event, &target.event),
                    (&mut tpl.instructions, &target.instructions),
                    (&mut tpl.job_id, &target.job_id),
                    (&mut tpl.caption_writer, &target.caption_writer),
                    (&mut tpl.creator_job_title, &target.creator_job_title),
                ] {
                    keep_existing(dst, have);
                }
                keep_existing_location(&mut tpl.location_created, &target.location_created);
                keep_existing_location(&mut tpl.location_shown, &target.location_shown);
                keep_existing_contact(&mut tpl.contact, &target.contact);
                if target.gps_latitude.is_some() && target.gps_longitude.is_some() {
                    tpl.gps_latitude = None;
                    tpl.gps_longitude = None;
                }
                if target.digital_source_type != DigitalSourceType::None {
                    tpl.digital_source_type = DigitalSourceType::None;
                }
                if target.rating > 0 {
                    tpl.rating = None;
                }
                if target.color_label != ColorLabel::None {
                    tpl.color_label = None;
                }
            }
        }
        tpl
    }
}

fn keep_existing(template_value: &mut String, existing: &str) {
    if !existing.trim().is_empty() {
        template_value.clear();
    }
}

fn keep_existing_location(tpl: &mut LocationInfo, have: &LocationInfo) {
    keep_existing(&mut tpl.sublocation, &have.sublocation);
    keep_existing(&mut tpl.city, &have.city);
    keep_existing(&mut tpl.state, &have.state);
    keep_existing(&mut tpl.country, &have.country);
    keep_existing(&mut tpl.country_code, &have.country_code);
}

fn keep_existing_contact(tpl: &mut CreatorContactInfo, have: &CreatorContactInfo) {
    keep_existing(&mut tpl.address, &have.address);
    keep_existing(&mut tpl.city, &have.city);
    keep_existing(&mut tpl.region, &have.region);
    keep_existing(&mut tpl.postal_code, &have.postal_code);
    keep_existing(&mut tpl.country, &have.country);
    keep_existing(&mut tpl.email, &have.email);
    keep_existing(&mut tpl.phone, &have.phone);
    keep_existing(&mut tpl.website, &have.website);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::TechnicalMeta;
    use std::collections::BTreeMap;
    use std::path::Path;

    fn template() -> MetadataTemplate {
        MetadataTemplate {
            name: "Match".into(),
            headline: "Cup final".into(),
            description: "Second half.".into(),
            keywords: vec!["football".into()],
            credit: "Agency".into(),
            event: "Final".into(),
            rating: Some(3),
            process_instantly: true,
            ..Default::default()
        }
    }

    fn photo() -> PhotoMetadata {
        PhotoMetadata {
            headline: "Kept".into(),
            keywords: vec!["oslo".into()],
            credit: "Me".into(),
            ..Default::default()
        }
    }

    fn apply(mode: TemplateApplyMode) -> PhotoMetadata {
        let mut meta = photo();
        let tpl = mode.template_for(&template(), &meta);
        tpl.apply_to(&mut meta, Path::new("/tmp/a.jpg"), &TechnicalMeta::default(), &BTreeMap::new(), 1);
        meta
    }

    #[test]
    fn modifiers_pick_modes_like_swiftui() {
        assert_eq!(TemplateApplyMode::from_modifiers(false, false), TemplateApplyMode::Replace);
        assert_eq!(TemplateApplyMode::from_modifiers(false, true), TemplateApplyMode::FillEmpty);
        assert_eq!(TemplateApplyMode::from_modifiers(true, true), TemplateApplyMode::Append);
    }

    #[test]
    fn fill_empty_only_touches_empty_fields() {
        let meta = apply(TemplateApplyMode::FillEmpty);
        assert_eq!(meta.headline, "Kept");
        assert_eq!(meta.credit, "Me");
        assert_eq!(meta.keywords, vec!["oslo".to_string()]);
        assert_eq!(meta.description, "Second half.");
        assert_eq!(meta.event, "Final");
        assert_eq!(meta.rating, 3);
    }

    #[test]
    fn append_adds_after_existing_text_and_lists() {
        let meta = apply(TemplateApplyMode::Append);
        assert!(meta.headline.starts_with("Kept") && meta.headline.contains("Cup final"));
        assert_eq!(meta.keywords, vec!["oslo".to_string(), "football".to_string()]);
    }

    #[test]
    fn replace_keeps_the_templates_own_behaviour() {
        let meta = apply(TemplateApplyMode::Replace);
        assert_eq!(meta.headline, "Cup final");
        assert_eq!(meta.credit, "Agency");
        assert_eq!(meta.keywords, vec!["football".to_string()]);
    }
}
