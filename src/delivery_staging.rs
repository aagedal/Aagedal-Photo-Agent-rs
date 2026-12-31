//! Staging for a frozen delivery plan: SwiftUI's `StagedDeliveryCoordinator` with the
//! `DeliveryStagingProductionFactory` renderer.
//!
//! Every item is re-checked against its frozen source revision, rendered with its resolved
//! metadata into `staging/deadline-<batch>/`, hashed, read back field by field, checked for
//! unrelated-metadata preservation and the per-file byte limit, and (with its voice memo) only
//! then marked verified. A failed item stops the batch and keeps its evidence; nothing is ever
//! deleted here.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use crate::delivery_journal::{
    CleanupToken, PRESERVATION_DOMAINS, PreservationDomain, PreservationReport, RenderSettingsDoc,
    StagingBatchResult, StagingBatchStatus, StagingFailureCode, StagingItemFailure,
    StagingItemResult, StagingItemStage, directory_url,
};
use crate::delivery_plan::{
    DeliveryPlan, ExportSnapshot, PlanItem, SourceRevision, applicable_fields, sha256_file,
    sha256_hex,
};

/// Marker error: the batch was cancelled before any staged output existed.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::tr!("Cancelled"))
    }
}

impl std::error::Error for Cancelled {}

/// What the renderer reports about the file it wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderOutcome {
    pub pixel_width: u32,
    pub pixel_height: u32,
}

/// The renderer, metadata reader and preservation checker behind staging.
pub trait StageRenderer: Send + Sync {
    /// Renders `item` with its resolved metadata into `out` (the format follows `export`).
    fn render(&self, plan: &DeliveryPlan, item: &PlanItem, out: &Path) -> Result<RenderOutcome>;
    /// Reads `staged` back and returns the controlled fields (of `checked`) that differ.
    fn verify_metadata(&self, item: &PlanItem, staged: &Path, checked: &[String]) -> Result<Vec<String>>;
    /// Source-versus-staged unrelated-metadata evidence.
    fn preservation(&self, item: &PlanItem, staged: &Path) -> Result<PreservationReport>;
}

/// Snapshot handed to the progress callback (`DeliveryStagingProgress`).
#[derive(Clone, Debug)]
pub struct StagingProgress {
    pub current_item_index: Option<usize>,
    pub items: Vec<StagingItemResult>,
}

impl StagingProgress {
    pub fn verified_item_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.stage == StagingItemStage::Verified)
            .count()
    }
}

/// `DeliveryRenderSettings` for a rendered item (`DeliveryStagingProductionFactory`).
pub fn render_settings(export: &ExportSnapshot, is_hdr: bool, outcome: RenderOutcome) -> RenderSettingsDoc {
    let (format, gamut, bit_depth, quality) = if is_hdr {
        let bits = match export.hdr_format.as_str() {
            "jpegGainMap" => None,
            "heic10bit" | "avif10bit" | "avifFFmpeg10bit" => Some(10),
            _ => Some(16),
        };
        let quality = (!matches!(export.hdr_format.as_str(), "tiff16bit" | "png16bit"))
            .then(|| (export.hdr_quality * 100.0).round() as i64);
        (&export.hdr_format, &export.hdr_gamut, bits, quality)
    } else {
        let quality = (!matches!(export.sdr_format.as_str(), "png" | "tiff"))
            .then(|| (export.sdr_quality * 100.0).round() as i64);
        (&export.sdr_format, &export.sdr_gamut, Some(8), quality)
    };
    RenderSettingsDoc {
        format_identifier: format.clone(),
        color_space_identifier: gamut.clone(),
        pixel_width: i64::from(outcome.pixel_width),
        pixel_height: i64::from(outcome.pixel_height),
        bit_depth,
        quality,
        maximum_output_byte_count: export.maximum_output_byte_count,
    }
}

/// `DeliveryStagingSizeEstimator`: raster plus twice the source, with 25 % headroom.
pub fn estimate_required_bytes(plan: &DeliveryPlan) -> Result<i64> {
    let export = &plan.render_and_write.export;
    let mut total: i64 = 0;
    for item in &plan.items {
        let source = &item.source_revision;
        let (w, h) = match (source.pixel_width, source.pixel_height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
            _ => bail!(crate::tr!("A reliable staging-space estimate could not be produced.")),
        };
        let (w, h) = match export.maximum_dimension().map(i64::from) {
            Some(limit) if w.max(h) > limit => {
                let scale = limit as f64 / w.max(h) as f64;
                (((w as f64) * scale).round() as i64, ((h as f64) * scale).round() as i64)
            }
            _ => (w, h),
        };
        let bpp = if item.is_hdr { 8 } else { 4 };
        let raster = w.checked_mul(h).and_then(|p| p.checked_mul(bpp));
        let item_bytes = raster
            .and_then(|r| r.checked_add(source.byte_count.checked_mul(2)?))
            .and_then(|b| b.checked_mul(5))
            .map(|b| b / 4)
            .ok_or_else(|| anyhow!(crate::tr!("The staging-space estimate is invalid.")))?;
        let memo = item.voice_memo.as_ref().map_or(0, |m| m.source_revision.byte_count);
        total = total
            .checked_add(item_bytes)
            .and_then(|t| t.checked_add(memo))
            .ok_or_else(|| anyhow!(crate::tr!("The staging-space estimate is invalid.")))?;
    }
    if total <= 0 {
        bail!(crate::tr!("The staging-space estimate is invalid."));
    }
    Ok(total)
}

/// Free bytes on the volume holding `path`.
pub fn available_capacity(path: &Path) -> Option<i64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a valid NUL-terminated path and `stat` is a writable statvfs.
        let rc = unsafe { libc::statvfs(c.as_ptr(), &mut stat) };
        (rc == 0).then(|| (stat.f_bavail as i64).saturating_mul(stat.f_frsize as i64))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        return Err(anyhow!(Cancelled));
    }
    Ok(())
}

/// Re-captures a frozen source and refuses any drift (`validateSource`).
fn validate_source(revision: &SourceRevision, index: usize) -> Result<(), StagingItemFailure> {
    let inspect = || StagingItemFailure {
        code: StagingFailureCode::SourceInspectionFailed,
        message: crate::tr!("The source could not be inspected.").into(),
    };
    let path = revision.path().ok_or_else(inspect)?;
    let actual = SourceRevision::capture(&path, None, None).map_err(|_| inspect())?;
    let _ = index;
    if !actual.is_exact_revision_of(revision) {
        return Err(StagingItemFailure {
            code: StagingFailureCode::SourceDrift,
            message: crate::tr!("The source bytes changed after confirmation.").into(),
        });
    }
    Ok(())
}

/// `StagedDeliveryCoordinator.stage`. A refusal before the batch exists is an `Err`; once the
/// batch directory exists the result carries the per-item outcome.
pub fn stage(
    plan: &DeliveryPlan,
    expected_fingerprint: &str,
    current_profile: &Value,
    staging_root: &Path,
    renderer: &dyn StageRenderer,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&StagingProgress),
) -> Result<StagingBatchResult> {
    check(cancel)?;
    plan.validate_frozen()
        .map_err(|_| anyhow!(crate::tr!("The frozen delivery plan is invalid or has been modified.")))?;
    if plan.fingerprint != expected_fingerprint {
        bail!(crate::tr!("The delivery plan changed after confirmation."));
    }
    if current_profile != &plan.profile {
        bail!(crate::tr!("The deadline profile changed after the delivery plan was frozen."));
    }
    for item in &plan.items {
        check(cancel)?;
        validate_source(&item.source_revision, item.item_index).map_err(|f| match f.code {
            StagingFailureCode::SourceDrift => anyhow!(crate::tr!("The source bytes for delivery item %lld changed after confirmation.", item.item_index)),
            _ => anyhow!(crate::tr!("The source for delivery item %lld could not be inspected.", item.item_index)),
        })?;
        if let Some(memo) = &item.voice_memo {
            validate_source(&memo.source_revision, item.item_index).map_err(|_| {
                anyhow!(crate::tr!("The source bytes for delivery item %lld changed after confirmation.", item.item_index))
            })?;
        }
    }
    let required = estimate_required_bytes(plan)?;
    check(cancel)?;
    let available = available_capacity(staging_root)
        .ok_or_else(|| anyhow!(crate::tr!("Available staging space could not be determined.")))?;
    if available < required {
        bail!(crate::tr!("Staging requires %lld bytes, but only %lld bytes are available.", required, available));
    }
    check(cancel)?;

    let batch_id = crate::swift_codable::new_uuid();
    let directory = staging_root.join(format!("deadline-{}", batch_id.to_ascii_lowercase()));
    std::fs::create_dir(&directory)
        .map_err(|_| anyhow!(crate::tr!("A unique delivery staging directory could not be created.")))?;
    let export = &plan.render_and_write.export;
    let mut results: Vec<StagingItemResult> = plan
        .items
        .iter()
        .map(|item| StagingItemResult {
            item_index: item.item_index,
            stage_input_fingerprint: item.stage_input_fingerprint.clone(),
            staged_relative_path: item.staged_relative_path.clone(),
            stage: StagingItemStage::Pending,
            staged_byte_count: None,
            staged_sha256: None,
            render_settings: None,
            metadata_preservation: None,
            checked_fields: applicable_fields(&item.resolved_metadata),
            mismatched_fields: Vec::new(),
            failure: None,
            voice_memo_staged_relative_path: None,
            voice_memo_staged_byte_count: None,
            voice_memo_staged_sha256: None,
        })
        .collect();
    let finish = |status, results: Vec<StagingItemResult>| StagingBatchResult {
        batch_id: batch_id.clone(),
        plan_fingerprint: plan.fingerprint.clone(),
        staging_directory_url: directory_url(&directory),
        required_bytes: required,
        status,
        items: results,
        cleanup_token: CleanupToken {
            batch_id: batch_id.clone(),
            plan_fingerprint: plan.fingerprint.clone(),
            staging_root_url: directory_url(staging_root),
            staging_directory_url: directory_url(&directory),
        },
    };
    let mut publish = |current: Option<usize>, results: &[StagingItemResult]| {
        progress(&StagingProgress {
            current_item_index: current,
            items: results.to_vec(),
        });
    };
    publish(None, &results);

    for (index, item) in plan.items.iter().enumerate() {
        let mut set_stage = |results: &mut Vec<StagingItemResult>, stage| {
            results[index].stage = stage;
            publish(Some(index), results);
        };
        if cancel.load(Ordering::SeqCst) {
            set_stage(&mut results, StagingItemStage::Cancelled);
            return Ok(finish(StagingBatchStatus::Cancelled, results));
        }
        let fail = |results: &mut Vec<StagingItemResult>, failure: StagingItemFailure| {
            results[index].stage = StagingItemStage::Failed;
            results[index].failure = Some(failure);
        };
        let generic = |stage: StagingItemStage| -> StagingItemFailure {
            let (code, message) = match stage {
                StagingItemStage::ValidatingSource => {
                    (StagingFailureCode::SourceInspectionFailed, crate::tr!("Source validation failed."))
                }
                StagingItemStage::RenderingOrCopying => {
                    (StagingFailureCode::RenderOrCopyFailed, crate::tr!("The staged render or copy failed."))
                }
                StagingItemStage::WritingMetadata => (
                    StagingFailureCode::MetadataWriteFailed,
                    crate::tr!("Writing resolved metadata to the staged file failed."),
                ),
                StagingItemStage::ReadingStagedBytes => (
                    StagingFailureCode::StagedBytesReadFailed,
                    crate::tr!("Reading the completed staged bytes failed."),
                ),
                StagingItemStage::VerifyingMetadata => (
                    StagingFailureCode::MetadataVerificationFailed,
                    crate::tr!("Read-back metadata verification failed."),
                ),
                StagingItemStage::VerifyingPreservation => (
                    StagingFailureCode::MetadataVerificationFailed,
                    crate::tr!("Unrelated metadata preservation verification failed."),
                ),
                StagingItemStage::CopyingVoiceMemo => (
                    StagingFailureCode::VoiceMemoCopyFailed,
                    crate::tr!("The voice-memo WAV could not be copied and verified."),
                ),
                _ => (StagingFailureCode::MetadataVerificationFailed, crate::tr!("Staging failed.")),
            };
            StagingItemFailure {
                code,
                message: message.into(),
            }
        };

        set_stage(&mut results, StagingItemStage::ValidatingSource);
        if let Err(failure) = validate_source(&item.source_revision, index) {
            fail(&mut results, failure);
            publish(Some(index), &results);
            return Ok(finish(StagingBatchStatus::Failed, results));
        }

        set_stage(&mut results, StagingItemStage::RenderingOrCopying);
        let out = directory.join(&item.staged_relative_path);
        let outcome = match renderer.render(plan, item, &out) {
            Ok(outcome) => outcome,
            Err(_) => {
                fail(&mut results, generic(StagingItemStage::RenderingOrCopying));
                publish(Some(index), &results);
                return Ok(finish(StagingBatchStatus::Failed, results));
            }
        };
        // The renderer embeds the resolved metadata in the same atomic write.
        set_stage(&mut results, StagingItemStage::WritingMetadata);

        set_stage(&mut results, StagingItemStage::ReadingStagedBytes);
        let (sha, byte_count) = match sha256_file(&out) {
            Ok(v) => v,
            Err(_) => {
                fail(&mut results, generic(StagingItemStage::ReadingStagedBytes));
                publish(Some(index), &results);
                return Ok(finish(StagingBatchStatus::Failed, results));
            }
        };
        results[index].staged_byte_count = Some(byte_count as i64);
        results[index].render_settings = Some(render_settings(export, item.is_hdr, outcome));

        set_stage(&mut results, StagingItemStage::VerifyingMetadata);
        let checked = results[index].checked_fields.clone();
        match renderer.verify_metadata(item, &out, &checked) {
            Ok(mismatched) if mismatched.is_empty() => {}
            Ok(mismatched) => {
                let count = mismatched.len();
                results[index].mismatched_fields = mismatched;
                fail(
                    &mut results,
                    StagingItemFailure {
                        code: StagingFailureCode::MetadataMismatch,
                        message: if count == 1 { crate::tr!("Read-back metadata did not match 1 controlled field.").to_string() } else { crate::tr!("Read-back metadata did not match %lld controlled fields.", count) },
                    },
                );
                publish(Some(index), &results);
                return Ok(finish(StagingBatchStatus::Failed, results));
            }
            Err(_) => {
                fail(&mut results, generic(StagingItemStage::VerifyingMetadata));
                publish(Some(index), &results);
                return Ok(finish(StagingBatchStatus::Failed, results));
            }
        }

        set_stage(&mut results, StagingItemStage::VerifyingPreservation);
        let report = match renderer.preservation(item, &out) {
            Ok(report) => report,
            Err(_) => {
                fail(&mut results, generic(StagingItemStage::VerifyingPreservation));
                publish(Some(index), &results);
                return Ok(finish(StagingBatchStatus::Failed, results));
            }
        };
        let acceptable = report
            .domains
            .iter()
            .all(|d| d.status == "match" || d.status == "unsupported");
        let mismatched = report.domains.iter().filter(|d| d.status == "mismatch").count();
        let unconfirmed = report.domains.iter().filter(|d| d.status == "unknown").count();
        results[index].metadata_preservation = Some(report);
        if !acceptable {
            let failure = if mismatched > 0 {
                StagingItemFailure {
                    code: StagingFailureCode::MetadataPreservationMismatch,
                    message: if mismatched == 1 { crate::tr!("Unrelated metadata did not match in 1 supported domain.").to_string() } else { crate::tr!("Unrelated metadata did not match in %lld supported domains.", mismatched) },
                }
            } else {
                StagingItemFailure {
                    code: StagingFailureCode::MetadataPreservationUnconfirmed,
                    message: if unconfirmed == 1 { crate::tr!("Unrelated metadata preservation could not be confirmed in 1 domain.").to_string() } else { crate::tr!("Unrelated metadata preservation could not be confirmed in %lld domains.", unconfirmed) },
                }
            };
            fail(&mut results, failure);
            publish(Some(index), &results);
            return Ok(finish(StagingBatchStatus::Failed, results));
        }
        if let Some(maximum) = export.maximum_output_byte_count
            && byte_count as i64 > maximum
        {
            fail(
                &mut results,
                StagingItemFailure {
                    code: StagingFailureCode::OutputExceedsMaximumByteCount,
                    message: crate::tr!(
                        "The final encoded output is %lld bytes; the configured maximum is %lld bytes."
                    , byte_count, maximum),
                },
            );
            publish(Some(index), &results);
            return Ok(finish(StagingBatchStatus::Failed, results));
        }

        if let Some(memo) = &item.voice_memo {
            set_stage(&mut results, StagingItemStage::CopyingVoiceMemo);
            let staged_memo = directory.join(&memo.staged_relative_path);
            let copied = memo
                .source_revision
                .path()
                .ok_or_else(|| anyhow!("no memo path"))
                .and_then(|src| Ok(std::fs::copy(src, &staged_memo)?));
            if copied.is_err() {
                fail(&mut results, generic(StagingItemStage::CopyingVoiceMemo));
                publish(Some(index), &results);
                return Ok(finish(StagingBatchStatus::Failed, results));
            }
            match sha256_file(&staged_memo) {
                Ok((memo_sha, memo_len))
                    if memo_len as i64 == memo.source_revision.byte_count
                        && memo_sha == memo.source_revision.sha256 =>
                {
                    results[index].voice_memo_staged_relative_path =
                        Some(memo.staged_relative_path.clone());
                    results[index].voice_memo_staged_byte_count = Some(memo_len as i64);
                    results[index].voice_memo_staged_sha256 = Some(memo_sha);
                }
                _ => {
                    fail(
                        &mut results,
                        StagingItemFailure {
                            code: StagingFailureCode::VoiceMemoVerificationFailed,
                            message: crate::tr!("The staged voice memo did not match the exact approved source bytes.")
                                .into(),
                        },
                    );
                    publish(Some(index), &results);
                    return Ok(finish(StagingBatchStatus::Failed, results));
                }
            }
        }

        results[index].staged_sha256 = Some(sha);
        set_stage(&mut results, StagingItemStage::Verified);
    }
    Ok(finish(StagingBatchStatus::Completed, results))
}

// ---------------------------------------------------------------------------------------------
// Production renderer
// ---------------------------------------------------------------------------------------------

/// Renders through `export::export_single_photo` with an `ExportPreset` derived from the plan.
pub struct ExportRenderer {
    pub decoder: std::sync::Arc<dyn crate::decoder::PhotoDecoder>,
}

/// The `ExportPreset` that renders a plan's export snapshot (no watermark, no C2PA signing,
/// full IPTC/XMP, embedded ICC profile).
pub fn preset_for(export: &ExportSnapshot) -> crate::export::ExportPreset {
    use crate::export::{ExportColorSpace, ExportFormat, ExportMetadataPolicy, ExportPreset};
    let format = match export.sdr_format.as_str() {
        "tiff" => ExportFormat::Tiff,
        "png" => ExportFormat::Png,
        "jxl" => ExportFormat::Jxl,
        "avif" | "avifFFmpeg" => ExportFormat::Avif,
        _ => ExportFormat::Jpeg,
    };
    let color_space = match export.sdr_gamut.as_str() {
        "displayP3" => ExportColorSpace::DisplayP3,
        "adobeRGB" => ExportColorSpace::AdobeRgb,
        "rec2020" => ExportColorSpace::Rec2020,
        _ => ExportColorSpace::Srgb,
    };
    ExportPreset {
        name: "Deadline Delivery".into(),
        format,
        jpeg_quality: ((export.sdr_quality * 100.0).round() as i64).clamp(1, 100) as u8,
        max_long_edge: export.maximum_dimension(),
        color_space,
        embed_icc_profile: true,
        metadata_policy: ExportMetadataPolicy::FullIptcXmp,
        watermark_enabled: false,
        check_required_fields: false,
        sign_c2pa: false,
        ..ExportPreset::default()
    }
}

/// The resolved plan metadata as this app's model.
pub fn expected_metadata(item: &PlanItem) -> crate::metadata::PhotoMetadata {
    crate::iptc_json::apply(&item.resolved_metadata, &crate::metadata::PhotoMetadata::default())
}

/// `IPTCMetadataVerificationField` → the `IPTCMetadata` keys it covers.
fn field_keys(field: &str) -> &[&str] {
    match field {
        "headline" => &["title"],
        "creator" => &["creators"],
        "localizedTitles" => &["localizedTitles"],
        "description" => &["description"],
        "extendedDescription" => &["extendedDescription"],
        "keywords" => &["keywords"],
        "personShown" => &["personShown"],
        "organisationsShownNames" => &["organisationsShownNames"],
        "organisationsShownCodes" => &["organisationsShownCodes"],
        "digitalSourceType" => &["digitalSourceType"],
        "urgency" => &["urgency"],
        "sceneCodes" => &["sceneCodes"],
        "subjectCodes" => &["subjectCodes"],
        "mediaTopics" => &["mediaTopics"],
        "genres" => &["genres"],
        "creatorJobTitle" => &["creatorJobTitle"],
        "descriptionWriter" => &["descriptionWriter"],
        "credit" => &["credit"],
        "copyright" => &["copyright"],
        "rightsUsageTerms" => &["rightsUsageTerms"],
        "webStatementOfRights" => &["webStatementOfRights"],
        "digitalImageGUID" => &["digitalImageGUID"],
        "imageSupplierImageID" => &["imageSupplierImageID"],
        "imageSuppliers" => &["imageSuppliers"],
        "jobId" => &["jobId"],
        "dateCreated" => &["dateCreated"],
        "city" => &["city"],
        "sublocation" => &["sublocation"],
        "provinceState" => &["provinceState"],
        "country" => &["country"],
        "countryCode" => &["countryCode"],
        "event" => &["event"],
        "instructions" => &["instructions"],
        "source" => &["source"],
        "creatorContactInfo" => &["creatorContactInfo"],
        "locationsCreated" => &["locationsCreated"],
        "locationsShown" => &["locationsShown"],
        "latitude" => &["latitude"],
        "longitude" => &["longitude"],
        "rating" => &["rating"],
        "label" => &["label"],
        _ => &[],
    }
}

/// Normalizes a field value for comparison: trimmed strings, and empty strings, arrays and
/// objects read as absent.
fn normalized(value: Option<&Value>) -> Option<Value> {
    match value? {
        Value::Null => None,
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| Value::String(t.to_string()))
        }
        Value::Array(items) => {
            let items: Vec<Value> = items.iter().filter_map(|v| normalized(Some(v))).collect();
            (!items.is_empty()).then_some(Value::Array(items))
        }
        Value::Object(map) => {
            let map: serde_json::Map<String, Value> = map
                .iter()
                .filter_map(|(k, v)| normalized(Some(v)).map(|v| (k.clone(), v)))
                .collect();
            (!map.is_empty()).then_some(Value::Object(map))
        }
        other => Some(other.clone()),
    }
}

/// The controlled fields of `checked` whose values differ between `expected` and `actual`.
pub fn mismatched_fields(
    expected: &crate::metadata::PhotoMetadata,
    actual: &crate::metadata::PhotoMetadata,
    checked: &[String],
) -> Vec<String> {
    let want = crate::iptc_json::to_record(expected, None);
    let have = crate::iptc_json::to_record(actual, None);
    checked
        .iter()
        .filter(|field| {
            field_keys(field).iter().any(|key| {
                let a = normalized(want.get(*key));
                let b = normalized(have.get(*key));
                match (&a, &b) {
                    (Some(Value::Number(x)), Some(Value::Number(y)))
                        if matches!(field.as_str(), "latitude" | "longitude") =>
                    {
                        (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(0.0)).abs() > 1e-5
                    }
                    _ => a != b,
                }
            })
        })
        .cloned()
        .collect()
}

/// A digest of the technical EXIF facts a rendition must carry over unchanged.
pub fn exif_identity(tech: &crate::metadata::TechnicalMeta) -> String {
    let round = |v: Option<f64>| v.map(|v| format!("{:.4e}", v)).unwrap_or_default();
    let fields = [
        tech.make.clone().unwrap_or_default(),
        tech.model.clone().unwrap_or_default(),
        tech.lens.clone().unwrap_or_default(),
        tech.captured.clone().unwrap_or_default(),
        tech.iso.map(|v| v.to_string()).unwrap_or_default(),
        round(tech.exposure_time_secs),
        round(tech.fnumber),
        round(tech.focal_length_mm),
    ];
    sha256_hex(fields.join("\u{1f}").as_bytes())
}

/// UTType-style identifier of a file's format.
pub fn format_identifier(path: &Path) -> String {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "public.jpeg".into(),
        "tif" | "tiff" => "public.tiff".into(),
        "png" => "public.png".into(),
        "heic" => "public.heic".into(),
        "dng" => "com.adobe.raw-image".into(),
        "avif" => "public.avif".into(),
        "jxl" => "public.jpeg-xl".into(),
        "" => "public.data".into(),
        other => format!("public.camera-raw-image.{other}"),
    }
}

impl StageRenderer for ExportRenderer {
    fn render(&self, plan: &DeliveryPlan, item: &PlanItem, out: &Path) -> Result<RenderOutcome> {
        let source = item
            .source_revision
            .path()
            .ok_or_else(|| anyhow!("The source has no local path."))?;
        let bundle = crate::metadata::read_metadata(&source);
        let mut tech = bundle.technical;
        let mut meta = expected_metadata(item);
        if plan.render_and_write.gps_policy == "remove" {
            tech.gps_latitude = None;
            tech.gps_longitude = None;
            tech.gps_altitude = None;
            meta.gps_latitude = None;
            meta.gps_longitude = None;
        }
        let settings = bundle.edits.unwrap_or_default();
        if item.is_hdr {
            // SwiftUI renders native HDR sources with the HDR export settings.
            let profile = settings.raw_decode_profile.unwrap_or_default();
            let full = self.decoder.load_linear_full_with_profile(&source, profile)?;
            let (w, h) = crate::hdr_delivery::write_hdr_rendition(
                &full,
                &source,
                out,
                &settings,
                &meta,
                &tech,
                item.item_index + 1,
                &plan.render_and_write.export,
            )?;
            return Ok(RenderOutcome {
                pixel_width: w,
                pixel_height: h,
            });
        }
        let preset = preset_for(&plan.render_and_write.export);
        let (w, h) = crate::export::export_single_photo(
            self.decoder.as_ref(),
            &source,
            out,
            &settings,
            &meta,
            &tech,
            &std::collections::BTreeMap::new(),
            item.item_index + 1,
            &preset,
        )?;
        Ok(RenderOutcome {
            pixel_width: w,
            pixel_height: h,
        })
    }

    fn verify_metadata(&self, item: &PlanItem, staged: &Path, checked: &[String]) -> Result<Vec<String>> {
        let actual = crate::metadata::read_metadata(staged).metadata;
        Ok(mismatched_fields(&expected_metadata(item), &actual, checked))
    }

    fn preservation(&self, item: &PlanItem, staged: &Path) -> Result<PreservationReport> {
        let source = item
            .source_revision
            .path()
            .ok_or_else(|| anyhow!("The source has no local path."))?;
        let source_tech = crate::metadata::read_metadata(&source).technical;
        let staged_tech = crate::metadata::read_metadata(staged).technical;
        let (a, b) = (exif_identity(&source_tech), exif_identity(&staged_tech));
        let exif = PreservationDomain {
            domain: "exif".into(),
            status: if a == b { "match" } else { "mismatch" }.into(),
            source_identity: Some(a),
            staged_identity: Some(b),
        };
        // A rendition rewrites descriptive IPTC/XMP from the frozen plan and never carries
        // Camera Raw settings, so those domains are an explicit format boundary.
        let mut domains = vec![exif];
        domains.extend(PRESERVATION_DOMAINS[1..].iter().map(|d| PreservationDomain {
            domain: d.to_string(),
            status: "unsupported".into(),
            source_identity: None,
            staged_identity: None,
        }));
        let source_c2pa = crate::metadata::file_has_embedded_c2pa(&source);
        let staged_c2pa = crate::metadata::file_has_embedded_c2pa(staged);
        let c2pa = match (source_c2pa, staged_c2pa) {
            (false, false) => "absentFromBoth",
            (true, false) => "removed",
            (false, true) => "added",
            (true, true) => "changed",
        };
        Ok(PreservationReport {
            source_format_identifier: format_identifier(&source),
            staged_format_identifier: format_identifier(staged),
            domains,
            c2pa_consequence: c2pa.into(),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::delivery_journal::verified_artifacts;
    use crate::delivery_plan::tests::{TestDir, sample_plan};

    /// Copies the source as the "render" and reports clean evidence.
    pub struct CopyRenderer {
        pub mismatch: Vec<String>,
    }

    impl StageRenderer for CopyRenderer {
        fn render(&self, _plan: &DeliveryPlan, item: &PlanItem, out: &Path) -> Result<RenderOutcome> {
            std::fs::copy(item.source_revision.path().unwrap(), out)?;
            Ok(RenderOutcome {
                pixel_width: 64,
                pixel_height: 48,
            })
        }

        fn verify_metadata(&self, _item: &PlanItem, _staged: &Path, _checked: &[String]) -> Result<Vec<String>> {
            Ok(self.mismatch.clone())
        }

        fn preservation(&self, _item: &PlanItem, _staged: &Path) -> Result<PreservationReport> {
            Ok(PreservationReport {
                source_format_identifier: "public.jpeg".into(),
                staged_format_identifier: "public.jpeg".into(),
                domains: PRESERVATION_DOMAINS
                    .iter()
                    .map(|d| PreservationDomain {
                        domain: d.to_string(),
                        status: "unsupported".into(),
                        source_identity: None,
                        staged_identity: None,
                    })
                    .collect(),
                c2pa_consequence: "absentFromBoth".into(),
            })
        }
    }

    #[test]
    fn stages_verifies_and_refuses_drift() {
        let dir = TestDir::new("staging");
        let source = dir.path().join("photo.jpg");
        std::fs::write(&source, b"source bytes").unwrap();
        let plan = sample_plan(&source);
        let root = dir.path().join("staging");
        std::fs::create_dir(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let mut stages = Vec::new();
        let result = stage(
            &plan,
            &plan.fingerprint,
            &plan.profile,
            &root,
            &CopyRenderer { mismatch: vec![] },
            &cancel,
            &mut |p| stages.push(p.items[0].stage),
        )
        .unwrap();
        assert_eq!(result.status, StagingBatchStatus::Completed);
        assert!(stages.contains(&StagingItemStage::VerifyingMetadata));
        assert_eq!(stages.last(), Some(&StagingItemStage::Verified));
        let item = &result.items[0];
        assert_eq!(item.staged_byte_count, Some(12));
        assert_eq!(item.render_settings.as_ref().unwrap().quality, Some(90));
        let artifacts = verified_artifacts(&plan, &result).unwrap();
        assert!(artifacts[0].local_path.ends_with("photo.jpg"));

        // A metadata mismatch fails the item with SwiftUI's message.
        let failed = stage(
            &plan,
            &plan.fingerprint,
            &plan.profile,
            &root,
            &CopyRenderer { mismatch: vec!["headline".into()] },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(failed.status, StagingBatchStatus::Failed);
        let failure = failed.items[0].failure.as_ref().unwrap();
        assert_eq!(failure.code, StagingFailureCode::MetadataMismatch);
        assert_eq!(failure.message, "Read-back metadata did not match 1 controlled field.");

        // Source drift after confirmation refuses the batch before it exists.
        std::fs::write(&source, b"changed bytes").unwrap();
        let err = stage(
            &plan,
            &plan.fingerprint,
            &plan.profile,
            &root,
            &CopyRenderer { mismatch: vec![] },
            &cancel,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "The source bytes for delivery item 0 changed after confirmation."
        );
        // A different expected fingerprint is refused.
        assert!(
            stage(&plan, "x", &plan.profile, &root, &CopyRenderer { mismatch: vec![] }, &cancel, &mut |_| {})
                .is_err()
        );
    }

    #[test]
    fn production_renderer_round_trips_controlled_fields() {
        use image::RgbImage;
        let dir = TestDir::new("render");
        let source = dir.path().join("photo.png");
        RgbImage::from_pixel(80, 40, image::Rgb([40, 60, 90])).save(&source).unwrap();
        let mut plan = sample_plan(&source);
        let meta = crate::metadata::PhotoMetadata {
            headline: "Storm hits coast".into(),
            description: "Waves break over the pier.".into(),
            creators: vec!["Ada Photographer".into()],
            copyright: "© 2026 Desk".into(),
            credit: "Desk".into(),
            keywords: vec!["storm".into(), "weather".into()],
            location_created: crate::metadata::LocationInfo {
                city: "Bergen".into(),
                country: "Norway".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        plan.items[0].resolved_metadata = crate::iptc_json::to_record(&meta, None);
        plan.items[0].stage_input_fingerprint =
            crate::delivery_plan::stage_fingerprint(&plan.items[0], &plan.render_and_write);
        plan.fingerprint = plan.compute_fingerprint();
        let renderer = ExportRenderer {
            decoder: std::sync::Arc::new(crate::decoder::RawlerDecoder::new()),
        };
        let out = dir.path().join("photo.jpg");
        let outcome = renderer.render(&plan, &plan.items[0], &out).unwrap();
        assert_eq!((outcome.pixel_width, outcome.pixel_height), (80, 40));
        let checked = applicable_fields(&plan.items[0].resolved_metadata);
        let mismatched = renderer.verify_metadata(&plan.items[0], &out, &checked).unwrap();
        assert!(mismatched.is_empty(), "mismatched: {mismatched:?}");
        let report = renderer.preservation(&plan.items[0], &out).unwrap();
        assert!(report.is_coherent(), "{report:?}");
        assert_eq!(report.c2pa_consequence, "absentFromBoth");
    }
}
