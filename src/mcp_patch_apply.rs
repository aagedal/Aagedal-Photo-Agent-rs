//! Applies an approved MCP IPTC patch plan from inside the app (Settings ▸ Local MCP Automation
//! ▸ Execute).
//!
//! The `photo-agent-mcp` helper only stages, lists and withdraws plans. Like SwiftUI's helper,
//! which "cannot execute photo metadata directly", approval and application are native. Each
//! photo goes through [`crate::metadata::write_metadata`], so it holds the photo's reservation,
//! follows SwiftUI's metadata write preset and keeps the sidecar ownership rules: a JPEG of a
//! RAW+JPEG pair writes only descriptive fields into the shared stem sidecar, never develop data.

use std::path::Path;

use anyhow::{Result, anyhow};
use chrono::Utc;

use crate::mcp::{
    IptcPatchPlan, IptcPatchPlanItem, PatchPlanStatus, append_operation_to, load_patch_plan_store_from,
    save_patch_plan_store_to,
};
use crate::metadata::PhotoMetadata;

/// Applies one plan item's field values, added keywords and added people to `meta`.
pub fn apply_patch(meta: &mut PhotoMetadata, item: &IptcPatchPlanItem) {
    for (raw_key, value) in &item.set_fields {
        let value = value.trim().to_string();
        match raw_key.trim().to_ascii_lowercase().as_str() {
            "headline" => meta.headline = value,
            "title" => meta.title = value,
            "description" | "caption" => meta.description = value,
            "credit" => meta.credit = value,
            "source" => meta.source = value,
            "copyright" | "rights" => meta.copyright = value,
            "creator" | "byline" => meta.creators = if value.is_empty() { Vec::new() } else { vec![value] },
            "city" => meta.location_created.city = value,
            "state" | "province" => meta.location_created.state = value,
            "country" => meta.location_created.country = value,
            "country_code" => meta.location_created.country_code = value,
            "sublocation" | "location" => meta.location_created.sublocation = value,
            "event" => meta.event = value,
            "job_id" | "transmission_reference" => meta.job_id = value,
            "instructions" => meta.instructions = value,
            "caption_writer" => meta.caption_writer = value,
            _ => {}
        }
    }
    let add = |list: &mut Vec<String>, values: &[String]| {
        for value in values.iter().map(|v| v.trim()).filter(|v| !v.is_empty()) {
            if !list.iter().any(|existing| existing == value) {
                list.push(value.to_string());
            }
        }
    };
    add(&mut meta.keywords, &item.add_keywords);
    add(&mut meta.person_shown, &item.add_persons);
}

fn apply_item(item: &IptcPatchPlanItem) -> Result<()> {
    let photo = Path::new(&item.photo_path);
    if !photo.is_file() {
        return Err(anyhow!("Target photo does not exist on disk: {}", photo.display()));
    }
    if !crate::decoder::is_supported_photo(photo) {
        return Err(anyhow!("Refusing to write metadata for non-photo path: {}", photo.display()));
    }
    let mut meta = crate::metadata::read_metadata(photo).metadata;
    apply_patch(&mut meta, item);
    crate::metadata::write_metadata(photo, &meta, None)?;
    Ok(())
}

/// Applies an **approved** plan in `dir` and marks it executed.
pub fn execute_iptc_patch_plan_in(dir: &Path, plan_id: &str) -> Result<IptcPatchPlan> {
    let plan = load_patch_plan_store_from(dir)
        .plans
        .into_iter()
        .find(|p| p.id == plan_id)
        .ok_or_else(|| anyhow!("IPTC patch plan '{plan_id}' not found"))?;
    if plan.status != PatchPlanStatus::Approved {
        return Err(anyhow!(
            "Plan '{plan_id}' must be approved before execution (current status: {:?})",
            plan.status
        ));
    }
    let mut written = 0usize;
    let mut errors = Vec::new();
    for item in &plan.items {
        match apply_item(item) {
            Ok(()) => written += 1,
            Err(e) => errors.push(format!("{}: {e:#}", item.photo_path)),
        }
    }
    if written == 0 && !errors.is_empty() {
        return Err(anyhow!("Failed to execute plan '{plan_id}': {}", errors.join("; ")));
    }
    // Re-read: the helper may have staged other plans while photos were written.
    let mut store = load_patch_plan_store_from(dir);
    let stored = store
        .plans
        .iter_mut()
        .find(|p| p.id == plan_id)
        .ok_or_else(|| anyhow!("IPTC patch plan '{plan_id}' not found"))?;
    let now = Utc::now().to_rfc3339();
    stored.status = PatchPlanStatus::Executed;
    stored.updated_at_utc = now.clone();
    stored.executed_at_utc = Some(now);
    stored.execution_summary = Some(if errors.is_empty() {
        format!("Applied IPTC patches to {written} photo(s).")
    } else {
        format!(
            "Applied IPTC patches to {written}/{} photo(s); {} error(s).",
            stored.items.len(),
            errors.len()
        )
    });
    let updated = stored.clone();
    save_patch_plan_store_to(dir, &store)?;
    let _ = append_operation_to(
        dir,
        "execute_iptc_patch_plan",
        format!("Executed plan '{}' ({written}/{} photos written)", updated.title, updated.items.len()),
        "executed",
    );
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn patches_set_fields_and_add_unique_keywords_and_people() {
        let mut meta = PhotoMetadata { keywords: vec!["football".into()], ..Default::default() };
        let item = IptcPatchPlanItem {
            photo_path: "/x.jpg".into(),
            set_fields: BTreeMap::from([
                ("Headline".to_string(), " Oslo derby ".to_string()),
                ("city".to_string(), "Oslo".to_string()),
                ("byline".to_string(), "Truls".to_string()),
                ("unknown".to_string(), "ignored".to_string()),
            ]),
            add_keywords: vec!["football".into(), "derby".into(), " ".into()],
            add_persons: vec!["Erling Haaland".into()],
        };
        apply_patch(&mut meta, &item);
        assert_eq!(meta.headline, "Oslo derby");
        assert_eq!(meta.location_created.city, "Oslo");
        assert_eq!(meta.creators, vec!["Truls".to_string()]);
        assert_eq!(meta.keywords, vec!["football".to_string(), "derby".to_string()]);
        assert_eq!(meta.person_shown, vec!["Erling Haaland".to_string()]);
    }

    #[test]
    fn only_approved_plans_execute() {
        let dir = crate::test_support::TempDir::new("mcp_patch_apply");
        let mut store = load_patch_plan_store_from(dir.path());
        store.plans.push(IptcPatchPlan {
            id: "p1".into(),
            title: "Plan".into(),
            rationale: String::new(),
            created_at_utc: String::new(),
            updated_at_utc: String::new(),
            status: PatchPlanStatus::PendingReview,
            items: vec![IptcPatchPlanItem {
                photo_path: dir.join("missing.jpg").to_string_lossy().into_owned(),
                set_fields: BTreeMap::new(),
                add_keywords: vec![],
                add_persons: vec![],
            }],
            executed_at_utc: None,
            execution_summary: None,
        });
        save_patch_plan_store_to(dir.path(), &store).unwrap();
        assert!(execute_iptc_patch_plan_in(dir.path(), "p1").unwrap_err().to_string().contains("must be approved"));
        crate::mcp::review_patch_plan_in(dir.path(), "p1", true).unwrap();
        // The only photo is missing, so nothing is written and the plan stays approved.
        assert!(execute_iptc_patch_plan_in(dir.path(), "p1").is_err());
        assert_eq!(load_patch_plan_store_from(dir.path()).plans[0].status, PatchPlanStatus::Approved);
    }
}
