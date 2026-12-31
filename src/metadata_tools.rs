use crate::metadata::{PhotoMetadata, TechnicalMeta};
use anyhow::{Result, anyhow};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime};
use regex::RegexBuilder;

/// Selects which IPTC/XMP fields participate in Batch Find & Replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindReplaceFields {
    pub headline: bool,
    pub title: bool,
    pub description: bool,
    pub keywords: bool,
    pub person_shown: bool,
    pub event: bool,
    pub location: bool,
    pub credits_and_rights: bool,
    pub instructions: bool,
}

impl Default for FindReplaceFields {
    fn default() -> Self {
        Self::all()
    }
}

impl FindReplaceFields {
    pub fn all() -> Self {
        Self {
            headline: true,
            title: true,
            description: true,
            keywords: true,
            person_shown: true,
            event: true,
            location: true,
            credits_and_rights: true,
            instructions: true,
        }
    }

    pub fn any_selected(&self) -> bool {
        self.headline
            || self.title
            || self.description
            || self.keywords
            || self.person_shown
            || self.event
            || self.location
            || self.credits_and_rights
            || self.instructions
    }
}

/// Configuration for Batch Find & Replace across IPTC/XMP metadata fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindReplaceOptions {
    pub find: String,
    pub replace: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub fields: FindReplaceFields,
}

/// One field-level match preview for a photo.
#[derive(Debug, Clone)]
pub struct FindReplacePreviewItem {
    pub file_name: String,
    pub field_label: &'static str,
    pub before: String,
    pub after: String,
    pub replacements: usize,
}

/// Compiled pattern ready to match/replace repeatedly across many photos.
pub struct CompiledFindPattern {
    regex: regex::Regex,
    use_regex: bool,
    replace: String,
}

impl CompiledFindPattern {
    pub fn compile(opts: &FindReplaceOptions) -> Result<Self> {
        if opts.find.is_empty() {
            return Err(anyhow!("Find pattern is empty"));
        }
        let raw_pattern = if opts.use_regex {
            opts.find.clone()
        } else {
            regex::escape(&opts.find)
        };
        let pattern = if opts.whole_word {
            format!(r"\b(?:{raw_pattern})\b")
        } else {
            raw_pattern
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!opts.case_sensitive)
            .build()
            .map_err(|e| anyhow!("Invalid find pattern: {e}"))?;
        Ok(Self {
            regex,
            use_regex: opts.use_regex,
            replace: opts.replace.clone(),
        })
    }

    pub fn replace_str(&self, input: &str) -> (String, usize) {
        if input.is_empty() {
            return (String::new(), 0);
        }
        let count = self.regex.find_iter(input).count();
        if count == 0 {
            return (input.to_string(), 0);
        }
        let replaced = if self.use_regex {
            self.regex.replace_all(input, self.replace.as_str()).into_owned()
        } else {
            self.regex
                .replace_all(input, regex::NoExpand(self.replace.as_str()))
                .into_owned()
        };
        (replaced, count)
    }
}

/// Apply Find & Replace to a single `PhotoMetadata` in place, returning total replacements made.
pub fn apply_find_replace_with_pattern(
    meta: &mut PhotoMetadata,
    pat: &CompiledFindPattern,
    fields: FindReplaceFields,
) -> usize {
    let mut total = 0usize;

    let apply_text = |s: &mut String| -> usize {
        let (out, n) = pat.replace_str(s);
        if n > 0 {
            *s = out;
        }
        n
    };

    if fields.headline {
        total += apply_text(&mut meta.headline);
    }
    if fields.title {
        total += apply_text(&mut meta.title);
    }
    if fields.description {
        total += apply_text(&mut meta.description);
        total += apply_text(&mut meta.extended_description);
        total += apply_text(&mut meta.alt_text);
    }
    if fields.keywords {
        let mut changed = false;
        let mut next = Vec::with_capacity(meta.keywords.len());
        for kw in &meta.keywords {
            let (out, n) = pat.replace_str(kw);
            if n > 0 {
                total += n;
                changed = true;
            }
            let trimmed = out.trim().to_string();
            if !trimmed.is_empty()
                && !next
                    .iter()
                    .any(|e: &String| e.eq_ignore_ascii_case(&trimmed))
            {
                next.push(trimmed);
            }
        }
        if changed {
            meta.keywords = next;
        }
    }
    if fields.person_shown {
        let mut changed = false;
        let mut next = Vec::with_capacity(meta.person_shown.len());
        for p in &meta.person_shown {
            let (out, n) = pat.replace_str(p);
            if n > 0 {
                total += n;
                changed = true;
            }
            let trimmed = out.trim().to_string();
            if !trimmed.is_empty()
                && !next
                    .iter()
                    .any(|e: &String| e.eq_ignore_ascii_case(&trimmed))
            {
                next.push(trimmed);
            }
        }
        if changed {
            meta.person_shown = next;
        }
    }
    if fields.event {
        total += apply_text(&mut meta.event);
    }
    if fields.location {
        for loc in [&mut meta.location_created, &mut meta.location_shown] {
            total += apply_text(&mut loc.sublocation);
            total += apply_text(&mut loc.city);
            total += apply_text(&mut loc.state);
            total += apply_text(&mut loc.country);
            total += apply_text(&mut loc.country_code);
        }
        for loc in meta
            .extra_locations_shown
            .iter_mut()
            .chain(meta.locations_created.iter_mut())
        {
            total += apply_text(&mut loc.sublocation);
            total += apply_text(&mut loc.city);
            total += apply_text(&mut loc.state);
            total += apply_text(&mut loc.country);
            total += apply_text(&mut loc.country_code);
        }
    }
    if fields.credits_and_rights {
        for c in &mut meta.creators {
            total += apply_text(c);
        }
        meta.creators.retain(|c| !c.trim().is_empty());
        total += apply_text(&mut meta.credit);
        total += apply_text(&mut meta.source);
        total += apply_text(&mut meta.copyright);
        total += apply_text(&mut meta.rights_usage_terms);
        total += apply_text(&mut meta.caption_writer);
        total += apply_text(&mut meta.creator_job_title);
    }
    if fields.instructions {
        total += apply_text(&mut meta.instructions);
        total += apply_text(&mut meta.job_id);
    }

    if total > 0 {
        meta.has_saved_metadata = true;
    }
    total
}

/// Preview field-level replacements across a slice of `(file_name, PhotoMetadata)` items.
/// Returns `(total_photos_matched, total_replacements, sample_preview_items)`.
pub fn preview_find_replace<'a>(
    items: impl IntoIterator<Item = (&'a str, &'a PhotoMetadata)>,
    opts: &FindReplaceOptions,
    max_samples: usize,
) -> Result<(usize, usize, Vec<FindReplacePreviewItem>)> {
    if opts.find.is_empty() || !opts.fields.any_selected() {
        return Ok((0, 0, Vec::new()));
    }
    let pat = CompiledFindPattern::compile(opts)?;
    let f = opts.fields;
    let mut photos_matched = 0usize;
    let mut total_replacements = 0usize;
    let mut samples = Vec::new();

    for (file_name, meta) in items {
        let mut photo_hits = 0usize;
        let mut check = |label: &'static str, value: &str| {
            let (after, n) = pat.replace_str(value);
            if n > 0 {
                photo_hits += n;
                if samples.len() < max_samples {
                    samples.push(FindReplacePreviewItem {
                        file_name: file_name.to_string(),
                        field_label: label,
                        before: truncate_preview(value, 64),
                        after: truncate_preview(&after, 64),
                        replacements: n,
                    });
                }
            }
        };

        if f.headline {
            check(tr!("Headline"), &meta.headline);
        }
        if f.title {
            check(tr!("Title"), &meta.title);
        }
        if f.description {
            check(tr!("Caption"), &meta.description);
            check(tr!("Ext. Caption"), &meta.extended_description);
            check(tr!("Alt Text"), &meta.alt_text);
        }
        if f.keywords {
            for kw in &meta.keywords {
                check(tr!("Keyword"), kw);
            }
        }
        if f.person_shown {
            for p in &meta.person_shown {
                check(tr!("Person"), p);
            }
        }
        if f.event {
            check(tr!("Event"), &meta.event);
        }
        if f.location {
            let structured = meta.extra_locations_shown.iter().chain(&meta.locations_created);
            for loc in [&meta.location_created, &meta.location_shown]
                .into_iter()
                .chain(structured)
            {
                check(tr!("Sublocation"), &loc.sublocation);
                check(tr!("City"), &loc.city);
                check(tr!("State"), &loc.state);
                check(tr!("Country"), &loc.country);
            }
        }
        if f.credits_and_rights {
            for c in &meta.creators {
                check(tr!("Creator"), c);
            }
            check(tr!("Credit"), &meta.credit);
            check(tr!("Source"), &meta.source);
            check(tr!("Copyright"), &meta.copyright);
            check(tr!("Usage Terms"), &meta.rights_usage_terms);
            check(tr!("Caption Writer"), &meta.caption_writer);
        }
        if f.instructions {
            check(tr!("Instructions"), &meta.instructions);
            check(tr!("Job ID"), &meta.job_id);
        }

        if photo_hits > 0 {
            photos_matched += 1;
            total_replacements += photo_hits;
        }
    }

    Ok((photos_matched, total_replacements, samples))
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let single_line = s.replace(['\r', '\n'], " ");
    let mut chars = single_line.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

// -----------------------------------------------------------------------------
// Batch Date / Time Shift (Camera Clock Sync & Timezone Adjustment)
// -----------------------------------------------------------------------------

/// Signed date/time delta applied to photo capture/creation timestamps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DateTimeOffset {
    pub days: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
}

impl DateTimeOffset {
    pub fn total_seconds(self) -> i64 {
        self.days
            .saturating_mul(86_400)
            .saturating_add(self.hours.saturating_mul(3_600))
            .saturating_add(self.minutes.saturating_mul(60))
            .saturating_add(self.seconds)
    }

    pub fn is_zero(self) -> bool {
        self.total_seconds() == 0
    }

    pub fn summary(self) -> String {
        let secs = self.total_seconds();
        if secs == 0 {
            return "0s (no shift)".to_string();
        }
        let sign = if secs >= 0 { "+" } else { "-" };
        let abs = secs.unsigned_abs();
        let d = abs / 86_400;
        let h = (abs % 86_400) / 3_600;
        let m = (abs % 3_600) / 60;
        let s = abs % 60;
        let mut parts = Vec::new();
        if d > 0 {
            parts.push(format!("{d}d"));
        }
        if h > 0 {
            parts.push(format!("{h}h"));
        }
        if m > 0 {
            parts.push(format!("{m}m"));
        }
        if s > 0 {
            parts.push(format!("{s}s"));
        }
        format!("{sign}{}", parts.join(" "))
    }
}

/// Shift an ISO 8601 / EXIF / date-only timestamp string by `offset`, preserving format & timezone.
pub fn shift_timestamp_string(raw: &str, offset: DateTimeOffset) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let delta = Duration::seconds(offset.total_seconds());

    // 1. RFC3339 / ISO 8601 with timezone offset (e.g. `2025-08-14T14:32:10+02:00` or `...Z`)
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        let shifted = dt + delta;
        if trimmed.ends_with('Z') || trimmed.ends_with('z') {
            return Some(shifted.format("%Y-%m-%dT%H:%M:%SZ").to_string());
        }
        return Some(shifted.to_rfc3339_opts(chrono::SecondsFormat::Secs, false));
    }

    // 2. ISO 8601 with space separator and timezone offset (e.g. `2025-08-14 14:32:10+0200` or `+02:00`)
    for fmt in [
        "%Y-%m-%d %H:%M:%S%:z",
        "%Y-%m-%d %H:%M:%S%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y:%m:%d %H:%M:%S%:z",
        "%Y:%m:%d %H:%M:%S%z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(trimmed, fmt) {
            let shifted = dt + delta;
            return Some(shifted.format(fmt).to_string());
        }
    }

    // 3. Naive ISO 8601 (`2025-08-14T14:32:10` or `2025-08-14 14:32:10`)
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M:%S%.f",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            let shifted = ndt + delta;
            let out_fmt = if trimmed.contains('T') {
                "%Y-%m-%dT%H:%M:%S"
            } else {
                "%Y-%m-%d %H:%M:%S"
            };
            return Some(shifted.format(out_fmt).to_string());
        }
    }

    // 4. EXIF colon format (`2025:08:14 14:32:10`) -> normalize to ISO or keep EXIF-compatible ISO
    if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, "%Y:%m:%d %H:%M:%S") {
        let shifted = ndt + delta;
        return Some(shifted.format("%Y-%m-%dT%H:%M:%S").to_string());
    }

    // 5. Date-only (`2025-08-14`)
    if let Ok(nd) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        let ndt = nd.and_hms_opt(0, 0, 0)?;
        let shifted = ndt + delta;
        if offset.hours == 0 && offset.minutes == 0 && offset.seconds == 0 {
            return Some(shifted.format("%Y-%m-%d").to_string());
        }
        return Some(shifted.format("%Y-%m-%dT%H:%M:%S").to_string());
    }

    None
}

/// Resolve the effective source timestamp for a photo (`date_created`, or fallback `technical.captured`).
pub fn effective_timestamp<'a>(
    meta: &'a PhotoMetadata,
    tech: &'a TechnicalMeta,
) -> Option<&'a str> {
    meta.date_created
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            tech.captured
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
}

/// Shift a photo's `date_created` (seeding from `technical.captured` if missing).
/// Returns `Some((before, after))` when updated.
pub fn apply_date_shift_to_metadata(
    meta: &mut PhotoMetadata,
    tech: &TechnicalMeta,
    offset: DateTimeOffset,
) -> Option<(String, String)> {
    let before = effective_timestamp(meta, tech)?.to_string();
    let after = shift_timestamp_string(&before, offset)?;
    meta.date_created = Some(after.clone());
    meta.has_saved_metadata = true;
    Some((before, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_replace_handles_case_whole_word_regex_and_field_scope() {
        let mut meta = PhotoMetadata {
            headline: "Press Conference in Oslo".to_string(),
            description: "Oslo summit hosted in oslo city hall; Osloers attend.".to_string(),
            keywords: vec!["Oslo".to_string(), "Summit".to_string(), "oslo".to_string()],
            person_shown: vec!["Ola Nordmann".to_string()],
            event: "Oslo Climate Summit".to_string(),
            ..Default::default()
        };

        // Whole-word case-insensitive should replace `Oslo` and `oslo` but NOT `Osloers`
        let opts = FindReplaceOptions {
            find: "oslo".to_string(),
            replace: "Bergen".to_string(),
            case_sensitive: false,
            whole_word: true,
            use_regex: false,
            fields: FindReplaceFields::all(),
        };
        let (photos, hits, samples) =
            preview_find_replace([("IMG_001.jpg", &meta)], &opts, 10).unwrap();
        assert_eq!(photos, 1);
        assert!(hits >= 5);
        assert!(!samples.is_empty());

        let pat = CompiledFindPattern::compile(&opts).unwrap();
        let applied = apply_find_replace_with_pattern(&mut meta, &pat, opts.fields);
        assert_eq!(applied, hits);
        assert_eq!(meta.headline, "Press Conference in Bergen");
        assert_eq!(
            meta.description,
            "Bergen summit hosted in Bergen city hall; Osloers attend."
        );
        // Keywords deduplicated after replacement
        assert_eq!(meta.keywords, vec!["Bergen".to_string(), "Summit".to_string()]);
        assert_eq!(meta.event, "Bergen Climate Summit");
    }

    #[test]
    fn find_replace_regex_capture_groups_work() {
        let mut meta = PhotoMetadata {
            headline: "Match #42 vs Match #07".to_string(),
            ..Default::default()
        };
        let opts = FindReplaceOptions {
            find: r"Match #(\d+)".to_string(),
            replace: "Game $1".to_string(),
            case_sensitive: true,
            whole_word: false,
            use_regex: true,
            fields: FindReplaceFields {
                headline: true,
                title: false,
                description: false,
                keywords: false,
                person_shown: false,
                event: false,
                location: false,
                credits_and_rights: false,
                instructions: false,
            },
        };
        let pat = CompiledFindPattern::compile(&opts).unwrap();
        let n = apply_find_replace_with_pattern(&mut meta, &pat, opts.fields);
        assert_eq!(n, 2);
        assert_eq!(meta.headline, "Game 42 vs Game 07");
    }

    #[test]
    fn shift_timestamp_preserves_iso_tz_exif_and_date_only() {
        let plus_one_hour = DateTimeOffset {
            days: 0,
            hours: 1,
            minutes: 0,
            seconds: 0,
        };
        assert_eq!(
            shift_timestamp_string("2025-08-14T23:30:00+02:00", plus_one_hour).as_deref(),
            Some("2025-08-15T00:30:00+02:00")
        );
        assert_eq!(
            shift_timestamp_string("2025-08-14T23:30:00Z", plus_one_hour).as_deref(),
            Some("2025-08-15T00:30:00Z")
        );
        assert_eq!(
            shift_timestamp_string("2025:08:14 10:15:00", DateTimeOffset {
                days: 0,
                hours: -2,
                minutes: 30,
                seconds: 0,
            })
            .as_deref(),
            Some("2025-08-14T08:45:00")
        );
        assert_eq!(
            shift_timestamp_string("2025-08-14", DateTimeOffset {
                days: 2,
                hours: 0,
                minutes: 0,
                seconds: 0,
            })
            .as_deref(),
            Some("2025-08-16")
        );
    }

    #[test]
    fn date_shift_falls_back_to_technical_captured() {
        let mut meta = PhotoMetadata::default();
        let tech = TechnicalMeta {
            captured: Some("2025:06:01 12:00:00".to_string()),
            ..Default::default()
        };
        let res = apply_date_shift_to_metadata(
            &mut meta,
            &tech,
            DateTimeOffset {
                days: 0,
                hours: -1,
                minutes: 0,
                seconds: 0,
            },
        );
        assert_eq!(
            res,
            Some((
                "2025:06:01 12:00:00".to_string(),
                "2025-06-01T11:00:00".to_string()
            ))
        );
        assert_eq!(meta.date_created.as_deref(), Some("2025-06-01T11:00:00"));
    }
}
