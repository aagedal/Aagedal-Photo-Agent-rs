use crate::export::ExportPreset;
use crate::faces::KnownPeopleDatabase;
use crate::metadata::{ColorLabel, DigitalSourceType, PhotoMetadata};
use crate::teams::TeamStore;
use crate::templates::{
    KeywordCategory, MetadataTemplate, WorkspaceSettings, app_config_dir, default_keyword_tree,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// 1. Hierarchical Structured Keyword Lists (Photo Mechanic & Lightroom style)
// ---------------------------------------------------------------------------

/// A node in a Photo Mechanic / Lightroom-compatible hierarchical keyword tree.
///
/// - `non_exportable`: corresponds to `[Category]` in Photo Mechanic (acts as a structural
///   grouping header and is skipped when writing parent keywords to IPTC `dc:subject`).
/// - `synonyms`: corresponds to `{synonym}` entries beneath/beside a term.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StructuredKeywordNode {
    pub name: String,
    pub non_exportable: bool,
    /// Optional role/title attached to a Structured Person Shown entry (`@title` line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub synonyms: Vec<String>,
    /// Optional `#keyword` side payloads (used by Structured Person Shown trees).
    pub related_keywords: Vec<String>,
    pub children: Vec<StructuredKeywordNode>,
}

/// Sanitize a person title before storage or serialization: replace embedded line breaks with
/// spaces, collapse surrounding whitespace, and return `None` when empty.
pub fn sanitized_structured_title(raw: Option<&str>) -> Option<String> {
    let raw = raw?;
    let flattened: String = raw
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let trimmed = flattened.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Descendant entry produced by activating a category (`[Container]`) node.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StructuredKeywordCategoryEntry {
    pub name: String,
    pub parent_category_name: Option<String>,
}

/// Bulk-add payload produced when selecting a category in Structured Person Shown or Keywords.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredKeywordCategoryActivation {
    pub category_name: String,
    pub entries: Vec<StructuredKeywordCategoryEntry>,
    pub related_keywords: Vec<String>,
}

impl StructuredKeywordCategoryActivation {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Leaf activation payload (primary value + synonyms + ancestor category names + `#related_keywords`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredKeywordActivation {
    pub values: Vec<String>,
    pub category_keywords: Vec<String>,
    pub related_keywords: Vec<String>,
}

/// A named controlled vocabulary / structured keyword list (multiple lists can be active at once).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StructuredKeywordList {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub source_format: String,
    pub nodes: Vec<StructuredKeywordNode>,
}

impl Default for StructuredKeywordList {
    fn default() -> Self {
        Self {
            id: "default".to_string(),
            name: "Editorial Keywords".to_string(),
            enabled: true,
            source_format: "built-in".to_string(),
            nodes: Vec::new(),
        }
    }
}

/// Flattened search/autocomplete hit from a structured keyword tree.
#[derive(Debug, Clone)]
pub struct FlattenedKeywordEntry {
    pub list_name: String,
    pub path: Vec<String>,
    pub exportable_ancestors: Vec<String>,
    pub name: String,
    pub non_exportable: bool,
    pub title: Option<String>,
    pub synonyms: Vec<String>,
    pub related_keywords: Vec<String>,
    pub depth: usize,
}

impl FlattenedKeywordEntry {
    pub fn display_path(&self) -> String {
        if self.path.is_empty() {
            self.name.clone()
        } else {
            format!("{} › {}", self.path.join(" › "), self.name)
        }
    }

    /// All keywords that should be applied for this entry given parent/synonym toggles.
    pub fn resolved_tags(&self, include_parents: bool, include_synonyms: bool) -> Vec<String> {
        let mut out = Vec::new();
        if include_parents {
            for p in &self.exportable_ancestors {
                if !p.trim().is_empty() && !out.iter().any(|e: &String| e.eq_ignore_ascii_case(p)) {
                    out.push(p.clone());
                }
            }
        }
        if !self.non_exportable
            && !self.name.trim().is_empty()
            && !out
                .iter()
                .any(|e: &String| e.eq_ignore_ascii_case(&self.name))
        {
            out.push(self.name.clone());
        }
        if include_synonyms {
            for s in &self.synonyms {
                if !s.trim().is_empty() && !out.iter().any(|e: &String| e.eq_ignore_ascii_case(s)) {
                    out.push(s.clone());
                }
            }
        }
        out
    }
}

/// Canonical Unicode + case-insensitive key for structured keyword/category lookup.
/// Diacritic-preserving (so `"mål"` != `"mal"` and `"Pål"` != `"Pal"`) while normalizing common
/// Latin NFD combining diacritic sequences to NFC so macOS NFD paths/inputs match NFC strings.
pub fn canonical_keyword_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut composed = String::with_capacity(trimmed.len());
    let mut chars = trimmed.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(&comb) = chars.peek()
            && let Some(precomposed) = compose_latin_diacritic(ch, comb)
        {
            chars.next();
            for lc in precomposed.to_lowercase() {
                composed.push(lc);
            }
            continue;
        }
        for lc in ch.to_lowercase() {
            composed.push(lc);
        }
    }
    composed
}

/// Diacritic-insensitive search folding key used for typed query matching (e.g. `@store` finds
/// `"Jonas Gahr Støre"`, `#al` finds `"Ål"`), kept distinct from `canonical_keyword_key` so
/// deduplication and identity lookups never merge distinct words.
pub fn search_fold_key(raw: &str) -> String {
    let canonical = canonical_keyword_key(raw);
    let mut out = String::with_capacity(canonical.len());
    for ch in canonical.chars() {
        match ch {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => out.push('a'),
            'æ' => out.push_str("ae"),
            'ç' | 'ć' | 'č' => out.push('c'),
            'é' | 'è' | 'ë' | 'ê' => out.push('e'),
            'í' | 'ì' | 'ï' | 'î' => out.push('i'),
            'ñ' => out.push('n'),
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'ø' => out.push('o'),
            'š' => out.push('s'),
            'ú' | 'ù' | 'ü' | 'û' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'ž' => out.push('z'),
            'ß' => out.push_str("ss"),
            // Skip stray combining marks if an uncommon NFD sequence survived composition.
            '\u{0300}'..='\u{036f}' => {}
            other => out.push(other),
        }
    }
    out
}

fn compose_latin_diacritic(base: char, comb: char) -> Option<char> {
    match (base, comb) {
        // Combining acute accent U+0301
        ('a', '\u{0301}') => Some('á'),
        ('A', '\u{0301}') => Some('Á'),
        ('e', '\u{0301}') => Some('é'),
        ('E', '\u{0301}') => Some('É'),
        ('i', '\u{0301}') => Some('í'),
        ('I', '\u{0301}') => Some('Í'),
        ('o', '\u{0301}') => Some('ó'),
        ('O', '\u{0301}') => Some('Ó'),
        ('u', '\u{0301}') => Some('ú'),
        ('U', '\u{0301}') => Some('Ú'),
        ('y', '\u{0301}') => Some('ý'),
        ('Y', '\u{0301}') => Some('Ý'),
        ('c', '\u{0301}') => Some('ć'),
        ('C', '\u{0301}') => Some('Ć'),
        // Combining grave accent U+0300
        ('a', '\u{0300}') => Some('à'),
        ('A', '\u{0300}') => Some('À'),
        ('e', '\u{0300}') => Some('è'),
        ('E', '\u{0300}') => Some('È'),
        ('i', '\u{0300}') => Some('ì'),
        ('I', '\u{0300}') => Some('Ì'),
        ('o', '\u{0300}') => Some('ò'),
        ('O', '\u{0300}') => Some('Ò'),
        ('u', '\u{0300}') => Some('ù'),
        ('U', '\u{0300}') => Some('Ù'),
        // Combining diaeresis U+0308
        ('a', '\u{0308}') => Some('ä'),
        ('A', '\u{0308}') => Some('Ä'),
        ('e', '\u{0308}') => Some('ë'),
        ('E', '\u{0308}') => Some('Ë'),
        ('i', '\u{0308}') => Some('ï'),
        ('I', '\u{0308}') => Some('Ï'),
        ('o', '\u{0308}') => Some('ö'),
        ('O', '\u{0308}') => Some('Ö'),
        ('u', '\u{0308}') => Some('ü'),
        ('U', '\u{0308}') => Some('Ü'),
        ('y', '\u{0308}') => Some('ÿ'),
        // Combining ring above U+030A (Nordic å/Å)
        ('a', '\u{030a}') => Some('å'),
        ('A', '\u{030a}') => Some('Å'),
        // Combining circumflex U+0302
        ('a', '\u{0302}') => Some('â'),
        ('A', '\u{0302}') => Some('Â'),
        ('e', '\u{0302}') => Some('ê'),
        ('E', '\u{0302}') => Some('Ê'),
        ('i', '\u{0302}') => Some('î'),
        ('I', '\u{0302}') => Some('Î'),
        ('o', '\u{0302}') => Some('ô'),
        ('O', '\u{0302}') => Some('Ô'),
        ('u', '\u{0302}') => Some('û'),
        ('U', '\u{0302}') => Some('Û'),
        // Combining tilde U+0303
        ('a', '\u{0303}') => Some('ã'),
        ('A', '\u{0303}') => Some('Ã'),
        ('n', '\u{0303}') => Some('ñ'),
        ('N', '\u{0303}') => Some('Ñ'),
        ('o', '\u{0303}') => Some('õ'),
        ('O', '\u{0303}') => Some('Õ'),
        // Combining cedilla U+0327
        ('c', '\u{0327}') => Some('ç'),
        ('C', '\u{0327}') => Some('Ç'),
        // Combining caron U+030C
        ('c', '\u{030c}') => Some('č'),
        ('C', '\u{030c}') => Some('Č'),
        ('s', '\u{030c}') => Some('š'),
        ('S', '\u{030c}') => Some('Š'),
        ('z', '\u{030c}') => Some('ž'),
        ('Z', '\u{030c}') => Some('Ž'),
        _ => None,
    }
}

impl StructuredKeywordList {
    pub fn count_nodes(&self) -> usize {
        fn count_rec(nodes: &[StructuredKeywordNode]) -> usize {
            nodes.iter().map(|n| 1 + count_rec(&n.children)).sum()
        }
        count_rec(&self.nodes)
    }

    pub fn count_leaves(&self) -> usize {
        fn count_rec(nodes: &[StructuredKeywordNode]) -> usize {
            nodes
                .iter()
                .map(|n| usize::from(!n.non_exportable) + count_rec(&n.children))
                .sum()
        }
        count_rec(&self.nodes)
    }

    /// Recursively collects all descendant non-container names under `node` in tree order,
    /// de-duplicated case- and canonical-Unicode-insensitively, carrying each entry's immediate
    /// parent category name.
    #[allow(dead_code)]
    pub fn descendant_entries(
        node: &StructuredKeywordNode,
        parent_category_name: Option<&str>,
    ) -> Vec<StructuredKeywordCategoryEntry> {
        let mut result = Vec::new();
        let mut seen = std::collections::HashSet::new();
        fn collect(
            current: &StructuredKeywordNode,
            current_cat: Option<&str>,
            seen: &mut std::collections::HashSet<String>,
            out: &mut Vec<StructuredKeywordCategoryEntry>,
        ) {
            for child in &current.children {
                if !child.non_exportable {
                    let trimmed = child.name.trim();
                    if !trimmed.is_empty() && seen.insert(canonical_keyword_key(trimmed)) {
                        out.push(StructuredKeywordCategoryEntry {
                            name: trimmed.to_string(),
                            parent_category_name: current_cat
                                .map(|s| s.to_string())
                                .filter(|s| !s.is_empty()),
                        });
                    }
                    if !child.children.is_empty() {
                        collect(child, current_cat, seen, out);
                    }
                } else {
                    let next_cat = child.name.trim();
                    let effective = if next_cat.is_empty() {
                        current_cat
                    } else {
                        Some(next_cat)
                    };
                    collect(child, effective, seen, out);
                }
            }
        }
        let init_cat = parent_category_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if node.non_exportable {
                    let t = node.name.trim();
                    if t.is_empty() { None } else { Some(t) }
                } else {
                    None
                }
            });
        collect(node, init_cat, &mut seen, &mut result);
        result
    }

    /// Collect all non-empty categories in a single bottom-up pass (no O(N·depth) re-walks) with
    /// disambiguated labels (`"Name — Category (N)"`, `"Name — Parent > Sub · Category (N)"`,
    /// and `"… #2"` ordinal suffixes when duplicate categories collide).
    fn indexed_categories(&self) -> Vec<(String, Vec<String>, StructuredKeywordCategoryActivation)> {
        let mut raw: Vec<(
            Vec<String>,
            &StructuredKeywordNode,
            Vec<StructuredKeywordCategoryEntry>,
        )> = Vec::new();

        fn collect_bottom_up<'a>(
            nodes: &'a [StructuredKeywordNode],
            current_cat: Option<&'a str>,
            ancestors: &mut Vec<String>,
            raw_out: &mut Vec<(
                Vec<String>,
                &'a StructuredKeywordNode,
                Vec<StructuredKeywordCategoryEntry>,
            )>,
        ) -> Vec<StructuredKeywordCategoryEntry> {
            let mut combined = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for node in nodes {
                if !node.non_exportable {
                    let trimmed = node.name.trim();
                    if !trimmed.is_empty() && seen.insert(canonical_keyword_key(trimmed)) {
                        combined.push(StructuredKeywordCategoryEntry {
                            name: trimmed.to_string(),
                            parent_category_name: current_cat
                                .map(|s| s.to_string())
                                .filter(|s| !s.is_empty()),
                        });
                    }
                    if !node.children.is_empty() {
                        ancestors.push(node.name.clone());
                        let child_entries =
                            collect_bottom_up(&node.children, current_cat, ancestors, raw_out);
                        ancestors.pop();
                        for e in child_entries {
                            if seen.insert(canonical_keyword_key(&e.name)) {
                                combined.push(e);
                            }
                        }
                    }
                } else {
                    let trimmed = node.name.trim();
                    let next_cat = if trimmed.is_empty() {
                        current_cat
                    } else {
                        Some(trimmed)
                    };
                    // Preserve pre-order listing of categories by reserving slot before recursing
                    let slot = raw_out.len();
                    let anc_snapshot = ancestors.clone();
                    if !trimmed.is_empty() {
                        raw_out.push((anc_snapshot, node, Vec::new()));
                    }
                    ancestors.push(node.name.clone());
                    let desc = collect_bottom_up(&node.children, next_cat, ancestors, raw_out);
                    ancestors.pop();
                    if !trimmed.is_empty() {
                        if desc.is_empty() {
                            raw_out.remove(slot);
                        } else {
                            raw_out[slot].2 = desc.clone();
                        }
                    }
                    for e in desc {
                        if seen.insert(canonical_keyword_key(&e.name)) {
                            combined.push(e);
                        }
                    }
                }
            }
            combined
        }

        let mut ancestors = Vec::new();
        let _ = collect_bottom_up(&self.nodes, None, &mut ancestors, &mut raw);

        let mut counts_by_name: HashMap<String, usize> = HashMap::new();
        for (_, node, _) in &raw {
            *counts_by_name
                .entry(canonical_keyword_key(&node.name))
                .or_insert(0) += 1;
        }

        let mut out = Vec::with_capacity(raw.len());
        let mut seen_labels = std::collections::HashSet::new();
        for (anc, node, entries) in raw {
            let name = node.name.trim();
            let norm = canonical_keyword_key(name);
            let count = entries.len();
            let mut candidate = if counts_by_name.get(&norm).copied().unwrap_or(0) > 1
                && !anc.is_empty()
            {
                format!("{name} — {} · Category ({count})", anc.join(" > "))
            } else {
                format!("{name} — Category ({count})")
            };
            if !seen_labels.insert(canonical_keyword_key(&candidate)) {
                let mut ordinal = 2usize;
                while !seen_labels
                    .insert(canonical_keyword_key(&format!("{candidate} #{ordinal}")))
                {
                    ordinal += 1;
                }
                candidate = format!("{candidate} #{ordinal}");
            }
            out.push((
                candidate,
                anc,
                StructuredKeywordCategoryActivation {
                    category_name: name.to_string(),
                    entries,
                    related_keywords: node.related_keywords.clone(),
                },
            ));
        }
        out
    }

    /// Typeahead labels for all non-empty categories (containers), formatted so typing the
    /// category name is a prefix match (e.g. `"Arbeiderpartiet — Category (12)"`).
    pub fn all_searchable_category_labels(&self) -> Vec<String> {
        self.indexed_categories()
            .into_iter()
            .map(|(label, _, _)| label)
            .collect()
    }

    /// Resolve an exact disambiguated category label to its activation payload (NFC/NFD aware).
    #[allow(dead_code)]
    pub fn category_activation_for_label(
        &self,
        label: &str,
    ) -> Option<StructuredKeywordCategoryActivation> {
        let needle = canonical_keyword_key(label);
        if needle.is_empty() {
            return None;
        }
        self.indexed_categories()
            .into_iter()
            .find(|(lbl, _, _)| canonical_keyword_key(lbl) == needle)
            .map(|(_, _, act)| act)
    }

    /// Resolve either a disambiguated category label or a bare category name (canonical Unicode aware).
    pub fn category_activation_for_name_or_label(
        &self,
        name_or_label: &str,
    ) -> Option<StructuredKeywordCategoryActivation> {
        let needle = canonical_keyword_key(name_or_label);
        if needle.is_empty() {
            return None;
        }
        let indexed = self.indexed_categories();
        if let Some((_, _, act)) = indexed
            .iter()
            .find(|(lbl, _, _)| canonical_keyword_key(lbl) == needle)
        {
            return Some(act.clone());
        }
        indexed
            .into_iter()
            .find(|(_, _, act)| canonical_keyword_key(&act.category_name) == needle)
            .map(|(_, _, act)| act)
    }

    /// Resolve a leaf name (or synonym) to its full activation payload (values + parent categories + `#related_keywords`).
    pub fn activation_for_name(&self, name: &str) -> Option<StructuredKeywordActivation> {
        let needle = canonical_keyword_key(name);
        if needle.is_empty() {
            return None;
        }
        fn find_rec(
            nodes: &[StructuredKeywordNode],
            cats: &mut Vec<String>,
            needle: &str,
        ) -> Option<StructuredKeywordActivation> {
            for node in nodes {
                if !node.non_exportable {
                    let matches = canonical_keyword_key(&node.name) == needle
                        || node
                            .synonyms
                            .iter()
                            .any(|s| canonical_keyword_key(s) == needle);
                    if matches {
                        let mut values = vec![node.name.trim().to_string()];
                        for syn in &node.synonyms {
                            let st = syn.trim();
                            if !st.is_empty()
                                && !values.iter().any(|v| v.eq_ignore_ascii_case(st))
                            {
                                values.push(st.to_string());
                            }
                        }
                        return Some(StructuredKeywordActivation {
                            values,
                            category_keywords: cats.clone(),
                            related_keywords: node.related_keywords.clone(),
                        });
                    }
                }
                if !node.children.is_empty() {
                    if node.non_exportable {
                        cats.push(node.name.trim().to_string());
                    }
                    let hit = find_rec(&node.children, cats, needle);
                    if node.non_exportable {
                        cats.pop();
                    }
                    if hit.is_some() {
                        return hit;
                    }
                }
            }
            None
        }
        let mut cats = Vec::new();
        find_rec(&self.nodes, &mut cats, &needle)
    }

    /// Build a lookup map of `canonical_keyword_key(name or synonym) -> sanitized title`
    /// for all exportable entries in this tree (used by `{persons:title}`, `{persons:titleFirst}`,
    /// `{persons:titleAfter}`, inline `@person` mentions, and Person Shown chip badges).
    pub fn person_titles_map(&self) -> HashMap<String, String> {
        fn walk(nodes: &[StructuredKeywordNode], map: &mut HashMap<String, String>) {
            for node in nodes {
                if !node.non_exportable
                    && let Some(title) = sanitized_structured_title(node.title.as_deref())
                {
                    let key = canonical_keyword_key(&node.name);
                    if !key.is_empty() {
                        map.entry(key).or_insert_with(|| title.clone());
                    }
                    for syn in &node.synonyms {
                        let skey = canonical_keyword_key(syn);
                        if !skey.is_empty() {
                            map.entry(skey).or_insert_with(|| title.clone());
                        }
                    }
                }
                walk(&node.children, map);
            }
        }
        let mut map = HashMap::new();
        walk(&self.nodes, &mut map);
        map
    }

    /// Look up the sanitized title for a person name (or synonym) using canonical Unicode matching.
    pub fn title_for_person(&self, name: &str) -> Option<String> {
        let needle = canonical_keyword_key(name);
        if needle.is_empty() {
            return None;
        }
        self.person_titles_map().remove(&needle)
    }

    /// Update the title on the first matching exportable node by canonical name. Returns `true` if found.
    pub fn set_title_for_person(&mut self, name: &str, title: Option<&str>) -> bool {
        let needle = canonical_keyword_key(name);
        if needle.is_empty() {
            return false;
        }
        let clean_title = sanitized_structured_title(title);
        fn update_rec(
            nodes: &mut [StructuredKeywordNode],
            needle: &str,
            clean_title: &Option<String>,
        ) -> bool {
            for node in nodes {
                if !node.non_exportable && canonical_keyword_key(&node.name) == needle {
                    node.title = clean_title.clone();
                    return true;
                }
                if update_rec(&mut node.children, needle, clean_title) {
                    return true;
                }
            }
            false
        }
        update_rec(&mut self.nodes, &needle, &clean_title)
    }

    /// True if any exportable node (or synonym) matches `name` via canonical Unicode lookup.
    pub fn contains_canonical_name(&self, name: &str) -> bool {
        let needle = canonical_keyword_key(name);
        if needle.is_empty() {
            return false;
        }
        fn has_rec(nodes: &[StructuredKeywordNode], needle: &str) -> bool {
            for node in nodes {
                if !node.non_exportable
                    && (canonical_keyword_key(&node.name) == needle
                        || node
                            .synonyms
                            .iter()
                            .any(|s| canonical_keyword_key(s) == needle))
                {
                    return true;
                }
                if has_rec(&node.children, needle) {
                    return true;
                }
            }
            false
        }
        has_rec(&self.nodes, &needle)
    }

    /// Add a top-level exportable entry if not already present by canonical name. Returns `true` if added.
    pub fn add_root_entry(&mut self, name: &str, title: Option<&str>) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() || self.contains_canonical_name(trimmed) {
            return false;
        }
        self.nodes.push(StructuredKeywordNode {
            name: trimmed.to_string(),
            non_exportable: false,
            title: sanitized_structured_title(title),
            synonyms: Vec::new(),
            related_keywords: Vec::new(),
            children: Vec::new(),
        });
        true
    }

    /// All non-container leaf names in tree order, deduplicated by canonical Unicode key.
    pub fn all_searchable_names(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for entry in self.flatten() {
            if !entry.non_exportable {
                let t = entry.name.trim();
                let key = canonical_keyword_key(t);
                if !key.is_empty() && seen.insert(key) {
                    out.push(t.to_string());
                }
            }
        }
        out
    }

    /// Search nodes in this list. When `include_containers` is true, non-empty category nodes
    /// matching `query` are returned ahead of individual leaves.
    #[allow(dead_code)]
    pub fn search_entries(
        &self,
        query: &str,
        limit: usize,
        include_containers: bool,
    ) -> Vec<FlattenedKeywordEntry> {
        let q = search_fold_key(query);
        if q.is_empty() || limit == 0 {
            return Vec::new();
        }
        let flat = self.flatten();
        let mut results = Vec::new();
        if include_containers {
            let non_empty_cats: std::collections::HashSet<String> = self
                .indexed_categories()
                .into_iter()
                .map(|(_, anc, act)| {
                    format!(
                        "{}::{}",
                        anc.iter()
                            .map(|a| canonical_keyword_key(a))
                            .collect::<Vec<_>>()
                            .join(">"),
                        canonical_keyword_key(&act.category_name)
                    )
                })
                .collect();
            for entry in &flat {
                if entry.non_exportable {
                    let key = format!(
                        "{}::{}",
                        entry
                            .path
                            .iter()
                            .map(|a| canonical_keyword_key(a))
                            .collect::<Vec<_>>()
                            .join(">"),
                        canonical_keyword_key(&entry.name)
                    );
                    if non_empty_cats.contains(&key) && search_fold_key(&entry.name).contains(&q) {
                        results.push(entry.clone());
                        if results.len() >= limit {
                            return results;
                        }
                    }
                }
            }
        }
        for entry in flat {
            if entry.non_exportable {
                continue;
            }
            let matched = search_fold_key(&entry.name).contains(&q)
                || entry
                    .title
                    .as_deref()
                    .is_some_and(|t| search_fold_key(t).contains(&q))
                || entry
                    .synonyms
                    .iter()
                    .any(|s| search_fold_key(s).contains(&q));
            if matched {
                results.push(entry);
                if results.len() >= limit {
                    break;
                }
            }
        }
        results
    }

    /// Flatten tree into ordered entries (suitable for tree UI rendering or search).
    pub fn flatten(&self) -> Vec<FlattenedKeywordEntry> {
        let mut out = Vec::new();
        fn walk(
            list_name: &str,
            nodes: &[StructuredKeywordNode],
            path: &mut Vec<String>,
            exp_ancestors: &mut Vec<String>,
            depth: usize,
            out: &mut Vec<FlattenedKeywordEntry>,
        ) {
            for node in nodes {
                out.push(FlattenedKeywordEntry {
                    list_name: list_name.to_string(),
                    path: path.clone(),
                    exportable_ancestors: exp_ancestors.clone(),
                    name: node.name.clone(),
                    non_exportable: node.non_exportable,
                    title: if node.non_exportable {
                        None
                    } else {
                        sanitized_structured_title(node.title.as_deref())
                    },
                    synonyms: node.synonyms.clone(),
                    related_keywords: node.related_keywords.clone(),
                    depth,
                });
                if !node.children.is_empty() {
                    path.push(node.name.clone());
                    if !node.non_exportable {
                        exp_ancestors.push(node.name.clone());
                    }
                    walk(list_name, &node.children, path, exp_ancestors, depth + 1, out);
                    if !node.non_exportable {
                        exp_ancestors.pop();
                    }
                    path.pop();
                }
            }
        }
        let mut path = Vec::new();
        let mut exp = Vec::new();
        walk(&self.name, &self.nodes, &mut path, &mut exp, 0, &mut out);
        out
    }
}

/// Toggle a structured keyword entry on `meta` (returns `true` if added, `false` if removed).
pub fn toggle_structured_entry(
    meta: &mut PhotoMetadata,
    entry: &FlattenedKeywordEntry,
    include_parents: bool,
    include_synonyms: bool,
) -> bool {
    let leaf = entry.name.trim();
    if leaf.is_empty() || entry.non_exportable {
        return false;
    }
    if let Some(pos) = meta
        .keywords
        .iter()
        .position(|k| k.eq_ignore_ascii_case(leaf))
    {
        meta.keywords.remove(pos);
        meta.has_saved_metadata = meta.has_descriptive_content();
        false
    } else {
        for tag in entry.resolved_tags(include_parents, include_synonyms) {
            meta.add_keyword(&tag);
        }
        meta.has_saved_metadata = true;
        true
    }
}

/// Parse a Photo Mechanic or Adobe Lightroom tab-indented structured keywords `.txt` file.
///
/// Supported syntax:
/// - Leading `\t` characters determine tree depth (or groups of 4 spaces if no tabs are used).
/// - `[Category]` marks a non-exportable structural category node.
/// - `{synonym}` on an indented child line (or multiple `{a} {b}` on a line) attaches synonyms
///   to the parent node.
/// - `term {syn1} {syn2}` inline synonym syntax is also supported.
/// - Lines starting with `#` or `//` are ignored as comments.
const ESCAPABLE_LEADING_MARKERS: [char; 5] = ['#', '{', '[', '@', '\\'];

fn escape_structured_keyword_name(name: &str) -> String {
    if name
        .chars()
        .next()
        .is_some_and(|c| ESCAPABLE_LEADING_MARKERS.contains(&c))
    {
        format!("\\{name}")
    } else {
        name.to_string()
    }
}

pub fn parse_structured_keywords_text(list_name: &str, text: &str) -> StructuredKeywordList {
    let clean_text = text.replace('\u{feff}', "").replace('\u{00a0}', " ");
    let mut roots: Vec<StructuredKeywordNode> = Vec::new();
    // Stack of (depth, path_of_indices_from_roots)
    let mut stack: Vec<(usize, Vec<usize>)> = Vec::new();

    for raw_line in clean_text.lines() {
        let trimmed_end = raw_line.trim_end();
        if trimmed_end.trim().is_empty() {
            continue;
        }
        // Count leading tabs + runs of 4 spaces as soft indent (capped at depth 64).
        let mut depth = 0usize;
        let mut pending_spaces = 0usize;
        let mut rest_byte = 0usize;
        for (idx, ch) in trimmed_end.char_indices() {
            if ch == '\t' {
                depth += 1;
                pending_spaces = 0;
                rest_byte = idx + ch.len_utf8();
            } else if ch == ' ' {
                pending_spaces += 1;
                if pending_spaces == 4 {
                    depth += 1;
                    pending_spaces = 0;
                }
                rest_byte = idx + ch.len_utf8();
            } else {
                rest_byte = idx;
                break;
            }
        }
        depth = depth.min(64);
        let rest = trimmed_end[rest_byte..].trim();

        if rest.is_empty() || rest.starts_with("//") {
            continue;
        }

        // Backslash-escaped literal keyword starting with a line marker (`\#`, `\{`, `\[`, `\@`, `\\`).
        if let Some(after_slash) = rest.strip_prefix('\\')
            && after_slash
                .chars()
                .next()
                .is_some_and(|c| ESCAPABLE_LEADING_MARKERS.contains(&c))
        {
            while stack.last().map(|(d, _)| *d >= depth).unwrap_or(false) {
                stack.pop();
            }
            let node = StructuredKeywordNode {
                name: after_slash.to_string(),
                non_exportable: false,
                title: None,
                synonyms: Vec::new(),
                related_keywords: Vec::new(),
                children: Vec::new(),
            };
            if let Some((_, parent_indices)) = stack.last() {
                let mut next_indices = parent_indices.clone();
                if let Some(parent) = get_node_mut(&mut roots, parent_indices) {
                    let child_idx = parent.children.len();
                    parent.children.push(node);
                    next_indices.push(child_idx);
                    stack.push((depth, next_indices));
                }
            } else {
                let root_idx = roots.len();
                roots.push(node);
                stack.push((depth, vec![root_idx]));
            }
            continue;
        }

        // Indented `@title` attaches an optional title to the parent exportable node (Structured Person Shown).
        if let Some(title_raw) = rest.strip_prefix('@') {
            if depth > 0
                && let Some(clean_title) = sanitized_structured_title(Some(title_raw))
            {
                while stack.len() > 1 && stack.last().map(|(d, _)| *d >= depth).unwrap_or(false) {
                    stack.pop();
                }
                if let Some((_, indices)) = stack.last()
                    && let Some(parent) = get_node_mut(&mut roots, indices)
                    && !parent.non_exportable
                {
                    parent.title = Some(clean_title);
                }
            }
            continue;
        }

        // Indented `#keyword` attaches a related keyword to the parent node (Structured Person Shown);
        // top-level `#` remains a comment line.
        if let Some(rk_raw) = rest.strip_prefix('#') {
            let rk = rk_raw.trim();
            if depth > 0 && !rk.is_empty() {
                while stack.len() > 1 && stack.last().map(|(d, _)| *d >= depth).unwrap_or(false) {
                    stack.pop();
                }
                if let Some((_, indices)) = stack.last()
                    && let Some(parent) = get_node_mut(&mut roots, indices)
                    && !parent
                        .related_keywords
                        .iter()
                        .any(|e| canonical_keyword_key(e) == canonical_keyword_key(rk))
                {
                    parent.related_keywords.push(rk.to_string());
                }
            }
            continue;
        }

        // Pure synonym line: `{syn1}` or `{syn1} {syn2}` -> attach to nearest ancestor on stack
        if rest.starts_with('{') && rest.ends_with('}') && !rest.contains('[') {
            let syns = extract_brace_synonyms(rest);
            if !syns.is_empty() {
                while stack.len() > 1 && stack.last().map(|(d, _)| *d >= depth).unwrap_or(false) {
                    stack.pop();
                }
                if let Some((_, indices)) = stack.last()
                    && let Some(parent) = get_node_mut(&mut roots, indices)
                {
                    for s in syns {
                        if !parent
                            .synonyms
                            .iter()
                            .any(|e| canonical_keyword_key(e) == canonical_keyword_key(&s))
                        {
                            parent.synonyms.push(s);
                        }
                    }
                }
            }
            continue;
        }

        // Parse node label, optional [Non-Exportable] brackets, and optional inline {synonyms}
        let mut inline_syns = Vec::new();
        let mut label_part = rest.to_string();
        if let Some(brace_pos) = rest.find('{') {
            label_part = rest[..brace_pos].trim().to_string();
            inline_syns = extract_brace_synonyms(&rest[brace_pos..]);
        }

        let (name, non_exportable) = if label_part.starts_with('[') && label_part.ends_with(']') {
            (
                label_part[1..label_part.len() - 1].trim().to_string(),
                true,
            )
        } else {
            (label_part.trim().to_string(), false)
        };

        if name.is_empty() {
            continue;
        }

        let node = StructuredKeywordNode {
            name,
            non_exportable,
            title: None,
            synonyms: inline_syns,
            related_keywords: Vec::new(),
            children: Vec::new(),
        };

        // Pop stack until top has strictly smaller depth
        while stack.last().map(|(d, _)| *d >= depth).unwrap_or(false) {
            stack.pop();
        }

        if let Some((_, parent_indices)) = stack.last() {
            let mut next_indices = parent_indices.clone();
            if let Some(parent) = get_node_mut(&mut roots, parent_indices) {
                let child_idx = parent.children.len();
                parent.children.push(node);
                next_indices.push(child_idx);
                stack.push((depth, next_indices));
            }
        } else {
            let root_idx = roots.len();
            roots.push(node);
            stack.push((depth, vec![root_idx]));
        }
    }

    let slug: String = list_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();

    StructuredKeywordList {
        id: format!("list-{}", slug.trim_matches('-')),
        name: list_name.to_string(),
        enabled: true,
        source_format: "photo-mechanic".to_string(),
        nodes: roots,
    }
}

/// Export a `StructuredKeywordList` back to Photo Mechanic / Lightroom tab-indented `.txt` format.
/// Preserves `@title`, `{synonym}`, `#relatedKeyword`, escapes leading line markers (`\#`, `\{`, `\[`, `\@`, `\\`),
/// skips `@title` on containers, and lifts children of empty-named parent nodes instead of emitting `[]`.
pub fn export_structured_keywords_text(list: &StructuredKeywordList) -> String {
    let mut out = String::new();
    fn write_nodes(nodes: &[StructuredKeywordNode], depth: usize, out: &mut String) {
        let indent = "\t".repeat(depth);
        for node in nodes {
            let trimmed_name = node.name.trim();
            if trimmed_name.is_empty() {
                // Never emit a bare `[]` or blank line; lift children up to the current depth.
                write_nodes(&node.children, depth, out);
                continue;
            }
            if node.non_exportable {
                out.push_str(&format!("{indent}[{trimmed_name}]\n"));
            } else {
                let escaped = escape_structured_keyword_name(trimmed_name);
                out.push_str(&format!("{indent}{escaped}\n"));
                if let Some(title) = sanitized_structured_title(node.title.as_deref()) {
                    out.push_str(&format!("{indent}\t@{title}\n"));
                }
            }
            for syn in &node.synonyms {
                let s = syn.trim();
                if !s.is_empty() {
                    out.push_str(&format!("{indent}\t{{{s}}}\n"));
                }
            }
            for rk in &node.related_keywords {
                let r = rk.trim();
                if !r.is_empty() {
                    out.push_str(&format!("{indent}\t#{r}\n"));
                }
            }
            write_nodes(&node.children, depth + 1, out);
        }
    }
    write_nodes(&list.nodes, 0, &mut out);
    out
}

fn extract_brace_synonyms(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            break;
        };
        let token = after[..close].trim();
        if !token.is_empty() {
            out.push(token.to_string());
        }
        rest = &after[close + 1..];
    }
    out
}

fn get_node_mut<'a>(
    roots: &'a mut [StructuredKeywordNode],
    indices: &[usize],
) -> Option<&'a mut StructuredKeywordNode> {
    let (&first, rest) = indices.split_first()?;
    let mut cur = roots.get_mut(first)?;
    for &idx in rest {
        cur = cur.children.get_mut(idx)?;
    }
    Some(cur)
}

/// Convert legacy flat `KeywordCategory` list into a default `StructuredKeywordList`.
pub fn keyword_list_from_legacy_tree(tree: &[KeywordCategory]) -> StructuredKeywordList {
    StructuredKeywordList {
        id: "editorial-default".to_string(),
        name: "Editorial Keywords".to_string(),
        enabled: true,
        source_format: "built-in".to_string(),
        nodes: tree
            .iter()
            .map(|cat| StructuredKeywordNode {
                name: cat.name.clone(),
                non_exportable: false,
                title: None,
                synonyms: Vec::new(),
                related_keywords: Vec::new(),
                children: cat
                    .tags
                    .iter()
                    .map(|t| StructuredKeywordNode {
                        name: t.clone(),
                        non_exportable: false,
                        title: None,
                        synonyms: Vec::new(),
                        related_keywords: Vec::new(),
                        children: Vec::new(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// `app_config_dir()/structured_keywords.json` (My Keywords lists).
pub fn structured_keywords_path() -> PathBuf {
    app_config_dir().join("structured_keywords.json")
}

/// `app_config_dir()/structured_person_shown.json` (the Person Names tree).
pub fn structured_person_shown_path() -> PathBuf {
    app_config_dir().join("structured_person_shown.json")
}

/// The built-in keyword list used when no `structured_keywords.json` exists yet.
pub fn seed_structured_keyword_lists(legacy_tree: &[KeywordCategory]) -> Vec<StructuredKeywordList> {
    let seed = if legacy_tree.is_empty() {
        default_keyword_tree()
    } else {
        legacy_tree.to_vec()
    };
    vec![keyword_list_from_legacy_tree(&seed)]
}

/// Parses `structured_keywords.json`. An empty array seeds the default list (as before); bytes
/// that aren't a list archive are an error, never a silent fallback to the seed.
pub fn parse_structured_keyword_lists_json(
    bytes: &[u8],
    legacy_tree: &[KeywordCategory],
) -> Result<Vec<StructuredKeywordList>, String> {
    let lists = serde_json::from_slice::<Vec<StructuredKeywordList>>(bytes).map_err(|e| e.to_string())?;
    if lists.is_empty() {
        return Ok(seed_structured_keyword_lists(legacy_tree));
    }
    Ok(lists)
}

pub fn encode_structured_keyword_lists(lists: &[StructuredKeywordList]) -> Result<Vec<u8>, String> {
    serde_json::to_string_pretty(lists)
        .map(String::into_bytes)
        .map_err(|e| e.to_string())
}

/// The empty Person Names tree (no file yet, or after Clear).
pub fn empty_structured_person_shown() -> StructuredKeywordList {
    StructuredKeywordList {
        id: "structured-person-shown".to_string(),
        name: "Structured Person Shown".to_string(),
        enabled: true,
        source_format: "person-shown".to_string(),
        nodes: Vec::new(),
    }
}

/// Parses `structured_person_shown.json`. Unparseable bytes are an error (a read failure),
/// never an empty list that the next save would write over the file.
pub fn parse_structured_person_shown_json(bytes: &[u8]) -> Result<StructuredKeywordList, String> {
    serde_json::from_slice::<StructuredKeywordList>(bytes).map_err(|e| e.to_string())
}

pub fn encode_structured_person_shown(list: &StructuredKeywordList) -> Result<Vec<u8>, String> {
    serde_json::to_string_pretty(list)
        .map(String::into_bytes)
        .map_err(|e| e.to_string())
}

/// Import either a JSON keyword list archive OR a Photo Mechanic / Lightroom `.txt` structured list.
pub fn import_structured_keyword_file(path: &Path) -> std::io::Result<Vec<StructuredKeywordList>> {
    let text = std::fs::read_to_string(path)?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Keywords");

    if ext == "json" || ext == "apkeys" || text.trim_start().starts_with('[') || text.trim_start().starts_with('{') {
        if let Ok(lists) = serde_json::from_str::<Vec<StructuredKeywordList>>(&text)
            && !lists.is_empty()
        {
            return Ok(lists);
        }
        if let Ok(single) = serde_json::from_str::<StructuredKeywordList>(&text) {
            return Ok(vec![single]);
        }
        if let Ok(legacy) = serde_json::from_str::<Vec<KeywordCategory>>(&text)
            && !legacy.is_empty()
        {
            let mut list = keyword_list_from_legacy_tree(&legacy);
            list.name = stem.to_string();
            return Ok(vec![list]);
        }
    }

    let parsed = parse_structured_keywords_text(stem, &text);
    if parsed.nodes.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "No structured keywords found in file",
        ));
    }
    Ok(vec![parsed])
}

/// Search across all enabled structured keyword lists for autocomplete suggestions.
pub fn search_structured_keywords(
    lists: &[StructuredKeywordList],
    query: &str,
    limit: usize,
) -> Vec<FlattenedKeywordEntry> {
    let q = search_fold_key(query);
    let mut hits = Vec::new();
    for list in lists.iter().filter(|l| l.enabled) {
        for entry in list.flatten() {
            if entry.non_exportable {
                continue;
            }
            let matched = if q.is_empty() {
                true
            } else {
                search_fold_key(&entry.name).contains(&q)
                    || entry
                        .title
                        .as_deref()
                        .is_some_and(|t| search_fold_key(t).contains(&q))
                    || entry
                        .synonyms
                        .iter()
                        .any(|s| search_fold_key(s).contains(&q))
                    || entry
                        .path
                        .iter()
                        .any(|p| search_fold_key(p).contains(&q))
            };
            if matched {
                hits.push(entry);
                if hits.len() >= limit {
                    return hits;
                }
            }
        }
    }
    hits
}

// ---------------------------------------------------------------------------
// 2. Structured Photo Metadata Import (CSV / TSV / JSON)
// ---------------------------------------------------------------------------

/// How imported structured metadata merges with existing photo metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MetadataImportMergeMode {
    #[default]
    FillEmpty,
    Overwrite,
    AppendTagsOnly,
}

impl MetadataImportMergeMode {
    pub const ALL: [Self; 3] = [Self::FillEmpty, Self::Overwrite, Self::AppendTagsOnly];

    pub fn label(self) -> &'static str {
        match self {
            Self::FillEmpty => "Fill Empty Fields",
            Self::Overwrite => "Overwrite Existing",
            Self::AppendTagsOnly => "Append Keywords & People Only",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::FillEmpty => "Only fills blank fields; appends keywords & people without erasing existing text.",
            Self::Overwrite => "Replaces non-empty imported fields on matching photos.",
            Self::AppendTagsOnly => "Leaves captions/credits intact; only merges keywords and persons shown.",
        }
    }
}

/// A single parsed structured metadata record (from a CSV/TSV row or JSON object).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StructuredMetadataRow {
    /// Target filename or stem (e.g. `IMG_0042.CR3` or `IMG_0042`). Empty applies to all selected.
    pub filename: String,
    pub headline: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub keywords: Vec<String>,
    pub person_shown: Vec<String>,
    pub creators: Vec<String>,
    pub copyright: Option<String>,
    pub rights_usage_terms: Option<String>,
    pub credit: Option<String>,
    pub source: Option<String>,
    pub event: Option<String>,
    pub instructions: Option<String>,
    pub job_id: Option<String>,
    pub caption_writer: Option<String>,
    pub organisation: Vec<String>,
    pub date_created: Option<String>,
    pub sublocation: Option<String>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub urgency: Option<u8>,
    pub rating: Option<u8>,
    pub color_label: Option<ColorLabel>,
    pub digital_source_type: Option<DigitalSourceType>,
}

impl StructuredMetadataRow {
    pub fn populated_field_count(&self) -> usize {
        let mut n = 0;
        for opt in [
            &self.headline,
            &self.title,
            &self.description,
            &self.copyright,
            &self.rights_usage_terms,
            &self.credit,
            &self.source,
            &self.event,
            &self.instructions,
            &self.job_id,
            &self.caption_writer,
            &self.date_created,
            &self.sublocation,
            &self.city,
            &self.state,
            &self.country,
            &self.country_code,
        ] {
            if opt.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
                n += 1;
            }
        }
        if !self.keywords.is_empty() {
            n += 1;
        }
        if !self.person_shown.is_empty() {
            n += 1;
        }
        if !self.creators.is_empty() {
            n += 1;
        }
        if !self.organisation.is_empty() {
            n += 1;
        }
        if self.urgency.is_some() {
            n += 1;
        }
        if self.rating.is_some() {
            n += 1;
        }
        if self.color_label.is_some() {
            n += 1;
        }
        if self.digital_source_type.is_some() {
            n += 1;
        }
        n
    }

    /// Apply this structured metadata row onto `target` according to `mode`.
    /// Returns the number of fields modified.
    pub fn apply_to(&self, target: &mut PhotoMetadata, mode: MetadataImportMergeMode) -> usize {
        let mut changed = 0;

        // Keywords & People always merge cleanly
        if !self.keywords.is_empty() {
            if mode == MetadataImportMergeMode::Overwrite {
                target.keywords.clear();
            }
            let before = target.keywords.len();
            for kw in &self.keywords {
                target.add_keyword(kw);
            }
            if target.keywords.len() != before || mode == MetadataImportMergeMode::Overwrite {
                changed += 1;
            }
        }
        if !self.person_shown.is_empty() {
            if mode == MetadataImportMergeMode::Overwrite {
                target.person_shown.clear();
            }
            let before = target.person_shown.len();
            for p in &self.person_shown {
                target.add_person(p);
            }
            if target.person_shown.len() != before || mode == MetadataImportMergeMode::Overwrite {
                changed += 1;
            }
        }

        if mode == MetadataImportMergeMode::AppendTagsOnly {
            if changed > 0 {
                target.has_saved_metadata = target.has_descriptive_content();
            }
            return changed;
        }

        let apply_str = |dst: &mut String, src: &Option<String>, changed: &mut usize| {
            if let Some(val) = src
                && !val.trim().is_empty()
                && (mode == MetadataImportMergeMode::Overwrite || dst.trim().is_empty())
                && dst != val
            {
                *dst = val.clone();
                *changed += 1;
            }
        };

        apply_str(&mut target.headline, &self.headline, &mut changed);
        apply_str(&mut target.title, &self.title, &mut changed);
        apply_str(&mut target.description, &self.description, &mut changed);
        apply_str(&mut target.copyright, &self.copyright, &mut changed);
        apply_str(
            &mut target.rights_usage_terms,
            &self.rights_usage_terms,
            &mut changed,
        );
        apply_str(&mut target.credit, &self.credit, &mut changed);
        apply_str(&mut target.source, &self.source, &mut changed);
        apply_str(&mut target.event, &self.event, &mut changed);
        apply_str(&mut target.instructions, &self.instructions, &mut changed);
        apply_str(&mut target.job_id, &self.job_id, &mut changed);
        apply_str(&mut target.caption_writer, &self.caption_writer, &mut changed);
        apply_str(
            &mut target.location_created.sublocation,
            &self.sublocation,
            &mut changed,
        );
        apply_str(&mut target.location_created.city, &self.city, &mut changed);
        apply_str(
            &mut target.location_created.state,
            &self.state,
            &mut changed,
        );
        apply_str(
            &mut target.location_created.country,
            &self.country,
            &mut changed,
        );
        apply_str(
            &mut target.location_created.country_code,
            &self.country_code,
            &mut changed,
        );

        if !self.creators.is_empty()
            && (mode == MetadataImportMergeMode::Overwrite || target.creators.is_empty())
        {
            target.creators = self.creators.clone();
            changed += 1;
        }
        if !self.organisation.is_empty()
            && (mode == MetadataImportMergeMode::Overwrite
                || target.organisation_in_image.is_empty())
        {
            target.organisation_in_image = self.organisation.clone();
            changed += 1;
        }
        if let Some(ref dc) = self.date_created
            && !dc.trim().is_empty()
            && (mode == MetadataImportMergeMode::Overwrite
                || target
                    .date_created
                    .as_deref()
                    .map(|s| s.trim().is_empty())
                    .unwrap_or(true))
        {
            target.date_created = Some(dc.clone());
            changed += 1;
        }
        if let Some(u) = self.urgency
            && (mode == MetadataImportMergeMode::Overwrite || target.urgency.is_none())
        {
            target.urgency = Some(u.clamp(1, 8));
            changed += 1;
        }
        if let Some(r) = self.rating
            && (mode == MetadataImportMergeMode::Overwrite || target.rating == 0)
        {
            target.rating = r.min(5);
            changed += 1;
        }
        if let Some(lbl) = self.color_label
            && (mode == MetadataImportMergeMode::Overwrite
                || target.color_label == ColorLabel::None)
        {
            target.color_label = lbl;
            changed += 1;
        }
        if let Some(dst) = self.digital_source_type
            && dst != DigitalSourceType::None
            && (mode == MetadataImportMergeMode::Overwrite
                || target.digital_source_type == DigitalSourceType::None)
        {
            target.digital_source_type = dst;
            changed += 1;
        }

        if changed > 0 {
            target.has_saved_metadata = target.has_descriptive_content();
        }
        changed
    }
}

/// Parsed structured metadata batch ready for preview and import.
#[derive(Debug, Clone)]
pub struct StructuredMetadataBatch {
    pub source_name: String,
    pub format_label: String,
    pub detected_columns: Vec<String>,
    pub rows: Vec<StructuredMetadataRow>,
}

/// Preview of how a `StructuredMetadataBatch` matches photos in the currently open folder.
#[derive(Debug, Clone)]
pub struct StructuredImportMatchItem {
    pub row_index: usize,
    pub photo_index: usize,
    pub photo_name: String,
    pub field_count: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Default)]
pub struct StructuredImportPreview {
    pub matched: Vec<StructuredImportMatchItem>,
    pub unmatched_filenames: Vec<String>,
}

/// Parse a CSV, TSV, semicolon-separated, or JSON structured metadata file.
pub fn parse_structured_metadata_file(path: &Path) -> std::io::Result<StructuredMetadataBatch> {
    let text = std::fs::read_to_string(path)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("import")
        .to_string();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    parse_structured_metadata_text(&name, &ext, &text)
}

pub fn parse_structured_metadata_text(
    source_name: &str,
    ext_hint: &str,
    text: &str,
) -> std::io::Result<StructuredMetadataBatch> {
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "File is empty",
        ));
    }

    if ext_hint == "json" || trimmed.starts_with('[') || trimmed.starts_with('{') {
        return parse_json_metadata(source_name, trimmed);
    }

    let first_line = trimmed.lines().next().unwrap_or("");
    let delimiter = if ext_hint == "tsv" || first_line.matches('\t').count() >= 1 {
        '\t'
    } else if first_line.matches(';').count() > first_line.matches(',').count() {
        ';'
    } else {
        ','
    };

    let format_label = match delimiter {
        '\t' => "TSV (Tab-Separated)",
        ';' => "CSV (Semicolon-Separated)",
        _ => "CSV (Comma-Separated)",
    }
    .to_string();

    let records = parse_delimited_records(trimmed, delimiter);
    if records.len() < 2 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Expected a header row and at least one data row",
        ));
    }

    let headers: Vec<String> = records[0].iter().map(|h| h.trim().to_string()).collect();
    let mut rows = Vec::new();
    for rec in records.iter().skip(1) {
        if rec.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let mut row = StructuredMetadataRow::default();
        for (col_idx, raw_val) in rec.iter().enumerate() {
            let Some(header) = headers.get(col_idx) else {
                continue;
            };
            let val = raw_val.trim();
            if val.is_empty() {
                continue;
            }
            assign_mapped_column(&mut row, header, val);
        }
        if !row.filename.is_empty() || row.populated_field_count() > 0 {
            rows.push(row);
        }
    }

    if rows.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "No recognizable metadata rows found",
        ));
    }

    Ok(StructuredMetadataBatch {
        source_name: source_name.to_string(),
        format_label,
        detected_columns: headers,
        rows,
    })
}

fn parse_json_metadata(
    source_name: &str,
    trimmed: &str,
) -> std::io::Result<StructuredMetadataBatch> {
    let val: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let mut rows = Vec::new();
    let mut cols: Vec<String> = Vec::new();

    match val {
        serde_json::Value::Array(items) => {
            for item in items {
                if let serde_json::Value::Object(map) = item {
                    let row = row_from_json_map(None, &map, &mut cols);
                    if !row.filename.is_empty() || row.populated_field_count() > 0 {
                        rows.push(row);
                    }
                }
            }
        }
        serde_json::Value::Object(map) => {
            // Either `{ "photos": [ ... ] }` / `{ "items": [ ... ] }` OR `{ "IMG_001.JPG": { ... } }`
            if let Some(arr) = map
                .get("photos")
                .or_else(|| map.get("items"))
                .or_else(|| map.get("rows"))
                .and_then(|v| v.as_array())
            {
                for item in arr {
                    if let serde_json::Value::Object(inner) = item {
                        let row = row_from_json_map(None, inner, &mut cols);
                        if !row.filename.is_empty() || row.populated_field_count() > 0 {
                            rows.push(row);
                        }
                    }
                }
            } else if map.values().any(|v| v.is_object()) {
                for (fname, item) in map {
                    if let serde_json::Value::Object(inner) = item {
                        let row = row_from_json_map(Some(fname), &inner, &mut cols);
                        if row.populated_field_count() > 0 {
                            rows.push(row);
                        }
                    }
                }
            } else {
                let row = row_from_json_map(None, &map, &mut cols);
                if row.populated_field_count() > 0 {
                    rows.push(row);
                }
            }
        }
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "JSON root must be an array or object",
            ));
        }
    }

    if rows.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "No metadata records found in JSON",
        ));
    }

    Ok(StructuredMetadataBatch {
        source_name: source_name.to_string(),
        format_label: "JSON Structured Metadata".to_string(),
        detected_columns: cols,
        rows,
    })
}

fn row_from_json_map(
    filename_key: Option<String>,
    map: &serde_json::Map<String, serde_json::Value>,
    cols: &mut Vec<String>,
) -> StructuredMetadataRow {
    let mut row = StructuredMetadataRow::default();
    if let Some(f) = filename_key {
        row.filename = f;
    }
    for (k, v) in map {
        if !cols.iter().any(|c| c == k) {
            cols.push(k.clone());
        }
        match v {
            serde_json::Value::String(s) => {
                if !s.trim().is_empty() {
                    assign_mapped_column(&mut row, k, s.trim());
                }
            }
            serde_json::Value::Number(n) => {
                assign_mapped_column(&mut row, k, &n.to_string());
            }
            serde_json::Value::Array(arr) => {
                let joined: Vec<String> = arr
                    .iter()
                    .filter_map(|e| e.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect();
                if !joined.is_empty() {
                    assign_mapped_column(&mut row, k, &joined.join("; "));
                }
            }
            _ => {}
        }
    }
    row
}

fn assign_mapped_column(row: &mut StructuredMetadataRow, header: &str, val: &str) {
    let norm: String = header
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();

    match norm.as_str() {
        "filename" | "file" | "image" | "imagename" | "name" | "sourcefile" | "path" | "filepath" => {
            let fname = Path::new(val)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(val);
            row.filename = fname.to_string();
        }
        "headline" | "objectnameheadline" => row.headline = Some(val.to_string()),
        "title" | "objectname" => row.title = Some(val.to_string()),
        "description" | "caption" | "captionabstract" | "imagedescription" => {
            row.description = Some(val.to_string())
        }
        "keywords" | "keyword" | "tags" | "subject" | "dcsubject" => {
            row.keywords.extend(split_list_values(val));
        }
        "personshown" | "personinimage" | "persons" | "people" | "person" => {
            row.person_shown.extend(split_list_values(val));
        }
        "creator" | "creators" | "photographer" | "byline" | "artist" | "author" => {
            row.creators.extend(split_list_values(val));
        }
        "copyright" | "copyrightnotice" | "rights" => row.copyright = Some(val.to_string()),
        "rightsusage" | "rightsusageterms" | "usageterms" => {
            row.rights_usage_terms = Some(val.to_string())
        }
        "credit" | "creditline" => row.credit = Some(val.to_string()),
        "source" | "agency" => row.source = Some(val.to_string()),
        "event" | "eventname" => row.event = Some(val.to_string()),
        "instructions" | "specialinstructions" => row.instructions = Some(val.to_string()),
        "jobid" | "transmissionreference" | "originaltransmissionreference" => {
            row.job_id = Some(val.to_string())
        }
        "captionwriter" | "writereditor" => row.caption_writer = Some(val.to_string()),
        "organisation" | "organization" | "organisationinimage" | "organizationinimage" | "team" => {
            row.organisation.extend(split_list_values(val));
        }
        "datecreated" | "date" | "datecaptured" | "datetimeoriginal" => {
            row.date_created = Some(val.to_string())
        }
        "sublocation" | "location" | "venue" => row.sublocation = Some(val.to_string()),
        "city" => row.city = Some(val.to_string()),
        "state" | "province" | "provincestate" => row.state = Some(val.to_string()),
        "country" | "countryname" => row.country = Some(val.to_string()),
        "countrycode" | "isocountrycode" => row.country_code = Some(val.to_string()),
        "urgency" => {
            if let Ok(u) = val.parse::<u8>() {
                row.urgency = Some(u.clamp(1, 8));
            }
        }
        "rating" | "stars" => {
            if let Ok(r) = val.parse::<u8>() {
                row.rating = Some(r.min(5));
            }
        }
        "colorlabel" | "label" | "color" => {
            if let Some(lbl) = parse_color_label(val) {
                row.color_label = Some(lbl);
            }
        }
        "digitalsourcetype" => {
            row.digital_source_type = Some(parse_digital_source_type(val));
        }
        _ => {}
    }
}

fn split_list_values(val: &str) -> Vec<String> {
    let sep = if val.contains(';') {
        ';'
    } else if val.contains('|') {
        '|'
    } else {
        ','
    };
    val.split(sep)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_color_label(val: &str) -> Option<ColorLabel> {
    match val.trim().to_ascii_lowercase().as_str() {
        "none" | "" => Some(ColorLabel::None),
        "red" | "select" => Some(ColorLabel::Red),
        "orange" => Some(ColorLabel::Orange),
        "yellow" | "second" => Some(ColorLabel::Yellow),
        "green" | "approved" => Some(ColorLabel::Green),
        "cyan" => Some(ColorLabel::Cyan),
        "blue" | "review" => Some(ColorLabel::Blue),
        "purple" | "to do" | "todo" => Some(ColorLabel::Purple),
        "pink" => Some(ColorLabel::Pink),
        "gray" | "grey" => Some(ColorLabel::Gray),
        _ => None,
    }
}

fn parse_digital_source_type(val: &str) -> DigitalSourceType {
    let low = val.trim().to_ascii_lowercase();
    if low.contains("digitalcapture") || low.contains("digital capture") {
        DigitalSourceType::DigitalCapture
    } else if low.contains("negative") {
        DigitalSourceType::NegativeFilm
    } else if low.contains("positive") {
        DigitalSourceType::PositiveFilm
    } else if low.contains("print") {
        DigitalSourceType::Print
    } else if low.contains("compositecapture") || low.contains("composite capture") {
        DigitalSourceType::CompositeCapture
    } else if low.contains("trainedalgorithmic") {
        DigitalSourceType::TrainedAlgorithmicMedia
    } else {
        DigitalSourceType::None
    }
}

/// RFC-4180 compliant delimited parser handling quoted fields and embedded newlines/commas.
fn parse_delimited_records(input: &str, delim: char) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut current_row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            in_quotes = true;
        } else if c == delim {
            current_row.push(std::mem::take(&mut field));
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            current_row.push(std::mem::take(&mut field));
            records.push(std::mem::take(&mut current_row));
        } else if c == '\n' {
            current_row.push(std::mem::take(&mut field));
            records.push(std::mem::take(&mut current_row));
        } else {
            field.push(c);
        }
    }
    if !field.is_empty() || !current_row.is_empty() {
        current_row.push(field);
        records.push(current_row);
    }
    records
}

/// Match a parsed `StructuredMetadataBatch` against a folder's photo filenames.
/// Matches by exact filename first (case-insensitive), then by filename stem (so a CSV listing
/// `IMG_001.JPG` matches `IMG_001.CR3` as well!).
pub fn build_import_preview(
    batch: &StructuredMetadataBatch,
    photo_names: &[String],
) -> StructuredImportPreview {
    let mut exact_map: HashMap<String, Vec<usize>> = HashMap::new();
    let mut stem_map: HashMap<String, Vec<usize>> = HashMap::new();

    for (idx, name) in photo_names.iter().enumerate() {
        exact_map
            .entry(name.to_ascii_lowercase())
            .or_default()
            .push(idx);
        if let Some(stem) = Path::new(name).file_stem().and_then(|s| s.to_str()) {
            stem_map
                .entry(stem.to_ascii_lowercase())
                .or_default()
                .push(idx);
        }
    }

    let mut preview = StructuredImportPreview::default();
    for (row_idx, row) in batch.rows.iter().enumerate() {
        let key = row.filename.trim().to_ascii_lowercase();
        let matched_indices = if key.is_empty() {
            Vec::new()
        } else if let Some(exact) = exact_map.get(&key) {
            exact.clone()
        } else {
            let row_stem = Path::new(&key)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&key);
            stem_map.get(row_stem).cloned().unwrap_or_default()
        };

        if matched_indices.is_empty() {
            if !row.filename.trim().is_empty() {
                preview.unmatched_filenames.push(row.filename.clone());
            }
            continue;
        }

        let summary = row
            .headline
            .as_deref()
            .or(row.description.as_deref())
            .map(|s| {
                let mut t: String = s.chars().take(48).collect();
                if s.chars().count() > 48 {
                    t.push('…');
                }
                t
            })
            .unwrap_or_else(|| {
                if !row.keywords.is_empty() {
                    format!("Tags: {}", row.keywords.join(", "))
                } else if !row.person_shown.is_empty() {
                    format!("People: {}", row.person_shown.join(", "))
                } else {
                    format!("{} field(s)", row.populated_field_count())
                }
            });

        for photo_idx in matched_indices {
            preview.matched.push(StructuredImportMatchItem {
                row_index: row_idx,
                photo_index: photo_idx,
                photo_name: photo_names[photo_idx].clone(),
                field_count: row.populated_field_count(),
                summary: summary.clone(),
            });
        }
    }

    preview
}

/// Parse a Photo Mechanic Code Replacement `.txt` file (`code\tvalue`) into key/value pairs.
pub fn parse_pm_code_replacements(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        let mut parts = line.split('\t');
        let Some(code) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(val) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        out.insert(code.to_string(), val.to_string());
    }
    out
}

// ---------------------------------------------------------------------------
// 3. Complete Portable App Backup Bundle (.apabackup.json)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppBackupBundle {
    pub version: u32,
    pub exported_at: String,
    pub workspace_settings: WorkspaceSettings,
    pub templates: Vec<MetadataTemplate>,
    pub custom_vars: BTreeMap<String, String>,
    pub structured_keyword_lists: Vec<StructuredKeywordList>,
    pub team_store: TeamStore,
    pub known_people: KnownPeopleDatabase,
    pub export_presets: Vec<ExportPreset>,
    pub favorites: Vec<PathBuf>,
}

impl Default for AppBackupBundle {
    fn default() -> Self {
        Self {
            version: 1,
            exported_at: chrono::Local::now().to_rfc3339(),
            workspace_settings: WorkspaceSettings::default(),
            templates: Vec::new(),
            custom_vars: BTreeMap::new(),
            structured_keyword_lists: Vec::new(),
            team_store: TeamStore::default(),
            known_people: KnownPeopleDatabase::default(),
            export_presets: Vec::new(),
            favorites: Vec::new(),
        }
    }
}

pub fn export_app_backup(path: &Path, bundle: &AppBackupBundle) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(bundle)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    std::fs::write(path, json)
}

pub fn import_app_backup(path: &Path) -> std::io::Result<AppBackupBundle> {
    let text = std::fs::read_to_string(path)?;
    serde_json::from_str::<AppBackupBundle>(&text)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_photo_mechanic_structured_keywords_hierarchy_and_synonyms() {
        let pm = "\
[Sports]
\tfootball
\t\t{soccer}
\t\t{fotball}
\t\tgoalkeeper {keeper}
\tskiing
\t\tcross-country
[News]
\tparliament
";
        let list = parse_structured_keywords_text("PM News & Sports", pm);
        assert_eq!(list.nodes.len(), 2);
        assert!(list.nodes[0].non_exportable);
        assert_eq!(list.nodes[0].name, "Sports");
        assert_eq!(list.nodes[0].children.len(), 2);
        assert_eq!(list.nodes[0].children[0].name, "football");
        assert_eq!(list.nodes[0].children[0].synonyms, vec!["soccer", "fotball"]);
        assert_eq!(list.nodes[0].children[0].children[0].name, "goalkeeper");
        assert_eq!(
            list.nodes[0].children[0].children[0].synonyms,
            vec!["keeper"]
        );

        let flat = list.flatten();
        let gk = flat.iter().find(|e| e.name == "goalkeeper").unwrap();
        // [Sports] is non-exportable, so exportable_ancestors should only include "football"!
        assert_eq!(gk.exportable_ancestors, vec!["football"]);
        assert_eq!(
            gk.resolved_tags(true, true),
            vec!["football", "goalkeeper", "keeper"]
        );

        // Round-trip export
        let exported = export_structured_keywords_text(&list);
        assert!(exported.contains("[Sports]"));
        assert!(exported.contains("\t\t{soccer}"));
    }

    #[test]
    fn parses_csv_and_matches_by_filename_and_stem() {
        let csv = "\
Filename,Headline,Description,Keywords,Person Shown,City,Rating,Label
IMG_001.JPG,\"Press Summit, Oslo\",\"Prime Minister speaks.\",\"politics; summit\",Anna Berg,Oslo,4,Green
IMG_002,Arrival,Delegates arrive.,diplomacy,Jonathan Holm,Bergen,3,Blue
MISSING_999.JPG,Other,Ignored,misc,,Oslo,1,Red
";
        let batch = parse_structured_metadata_text("press.csv", "csv", csv).unwrap();
        assert_eq!(batch.rows.len(), 3);
        assert_eq!(batch.rows[0].headline.as_deref(), Some("Press Summit, Oslo"));
        assert_eq!(batch.rows[0].keywords, vec!["politics", "summit"]);
        assert_eq!(batch.rows[0].rating, Some(4));
        assert_eq!(batch.rows[0].color_label, Some(ColorLabel::Green));

        let photos = vec!["IMG_001.CR3".to_string(), "IMG_002.NEF".to_string()];
        let preview = build_import_preview(&batch, &photos);
        assert_eq!(preview.matched.len(), 2);
        assert_eq!(preview.unmatched_filenames, vec!["MISSING_999.JPG"]);

        let mut meta = PhotoMetadata::default();
        meta.headline = "Existing Headline".to_string();
        let changed = batch.rows[0].apply_to(&mut meta, MetadataImportMergeMode::FillEmpty);
        assert!(changed > 0);
        // FillEmpty keeps existing headline, fills description & keywords
        assert_eq!(meta.headline, "Existing Headline");
        assert_eq!(meta.description, "Prime Minister speaks.");
        assert_eq!(meta.keywords, vec!["politics", "summit"]);
        assert_eq!(meta.person_shown, vec!["Anna Berg"]);

        // Overwrite replaces headline
        batch.rows[0].apply_to(&mut meta, MetadataImportMergeMode::Overwrite);
        assert_eq!(meta.headline, "Press Summit, Oslo");
    }

    #[test]
    fn parses_pm_code_replacements() {
        let txt = "# Football codes\nnor9\tErling Haaland\nnor10\tMartin Ødegaard\n";
        let map = parse_pm_code_replacements(txt);
        assert_eq!(map.get("nor9").map(String::as_str), Some("Erling Haaland"));
        assert_eq!(map.get("nor10").map(String::as_str), Some("Martin Ødegaard"));
    }

    #[test]
    fn category_search_and_activation_expands_descendants_and_disambiguates() {
        let tree_text = "\
[Politics]
\t[Arbeiderpartiet]
\t\tJonas Gahr Støre
\t\t\t#politics
\t\tTonje Brenna
\t[Høyre]
\t\tErna Solberg
\t\t[Youth Wing]
\t\t\tOla Nordmann
[Sports]
\t[Empty Team]
\t[Youth Wing]
\t\tKari Nordmann
";
        let list = parse_structured_keywords_text("Structured Person Shown", tree_text);
        let labels = list.all_searchable_category_labels();
        assert!(labels.contains(&"Politics — Category (4)".to_string()));
        assert!(labels.contains(&"Arbeiderpartiet — Category (2)".to_string()));
        assert!(labels.contains(&"Høyre — Category (2)".to_string()));
        assert!(labels.contains(&"Youth Wing — Politics > Høyre · Category (1)".to_string()));
        assert!(labels.contains(&"Youth Wing — Sports · Category (1)".to_string()));
        assert!(!labels.iter().any(|l| l.contains("Empty Team")));

        let politics = list
            .category_activation_for_name_or_label("Politics")
            .unwrap();
        let names: Vec<&str> = politics.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Jonas Gahr Støre",
                "Tonje Brenna",
                "Erna Solberg",
                "Ola Nordmann"
            ]
        );
        let parents: Vec<Option<&str>> = politics
            .entries
            .iter()
            .map(|e| e.parent_category_name.as_deref())
            .collect();
        assert_eq!(
            parents,
            vec![
                Some("Arbeiderpartiet"),
                Some("Arbeiderpartiet"),
                Some("Høyre"),
                Some("Youth Wing")
            ]
        );

        let sports_youth = list
            .category_activation_for_label("Youth Wing — Sports · Category (1)")
            .unwrap();
        assert_eq!(sports_youth.entries.len(), 1);
        assert_eq!(sports_youth.entries[0].name, "Kari Nordmann");

        let with_containers = list.search_entries("arbeider", 20, true);
        assert!(!with_containers.is_empty());
        assert!(with_containers[0].non_exportable);
        assert_eq!(with_containers[0].name, "Arbeiderpartiet");
        let leaves_only = list.search_entries("arbeider", 20, false);
        assert!(leaves_only.is_empty());

        let act = list.activation_for_name("Jonas Gahr Støre").unwrap();
        assert_eq!(act.related_keywords, vec!["politics".to_string()]);
        assert_eq!(act.category_keywords, vec!["Politics", "Arbeiderpartiet"]);
    }

    #[test]
    fn duplicate_top_level_categories_disambiguated_with_ordinals_and_nfc_nfd_lookup() {
        let tree_text = "[Café]\n\tAlice\n[Café]\n\tBob\n";
        let list = parse_structured_keywords_text("People", tree_text);

        let labels = list.all_searchable_category_labels();
        assert_eq!(
            labels,
            vec![
                "Café — Category (1)".to_string(),
                "Café — Category (1) #2".to_string(),
            ]
        );

        let first = list
            .category_activation_for_label("Cafe\u{0301} — Category (1)")
            .unwrap();
        assert_eq!(
            first.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Alice"]
        );

        let second = list
            .category_activation_for_label("Café — Category (1) #2")
            .unwrap();
        assert_eq!(
            second.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Bob"]
        );
    }

    #[test]
    fn structured_person_titles_escaping_and_empty_parent_lifting_round_trip() {
        let raw = "\
[Politics]
\tJonas Gahr Støre
\t\t@statsminister
\t\t{Støre}
\t\t#regjeringen
\t\\@handle
\t\\#MeToo
";
        let list = parse_structured_keywords_text("People", raw);
        assert_eq!(
            list.title_for_person("Jonas Gahr Støre").as_deref(),
            Some("statsminister")
        );
        // Synonym lookup also resolves title
        assert_eq!(
            list.title_for_person("Støre").as_deref(),
            Some("statsminister")
        );
        // Diacritic-preserving canonical key keeps Pål != Pal while search_fold matches both
        assert_ne!(canonical_keyword_key("Pål"), canonical_keyword_key("Pal"));
        assert_eq!(search_fold_key("Pål"), search_fold_key("Pal"));
        assert_eq!(search_fold_key("Støre"), "store");

        // Export and re-parse preserves @title and escaped leading markers
        let exported = export_structured_keywords_text(&list);
        assert!(exported.contains("\t\t@statsminister\n"));
        assert!(exported.contains("\t\\@handle\n"));
        assert!(exported.contains("\t\\#MeToo\n"));
        let reparsed = parse_structured_keywords_text("People", &exported);
        assert_eq!(
            reparsed.title_for_person("Jonas Gahr Støre").as_deref(),
            Some("statsminister")
        );
        assert!(reparsed.contains_canonical_name("@handle"));
        assert!(reparsed.contains_canonical_name("#MeToo"));

        // Empty-named parent node lifts children instead of emitting `[]` (PR #165)
        let bad = StructuredKeywordList {
            id: "test".into(),
            name: "Test".into(),
            enabled: true,
            source_format: "test".into(),
            nodes: vec![StructuredKeywordNode {
                name: "   ".into(),
                non_exportable: true,
                title: Some("should-not-emit".into()),
                children: vec![StructuredKeywordNode {
                    name: "Child".into(),
                    title: Some("line1\nline2".into()),
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        let ser = export_structured_keywords_text(&bad);
        assert!(!ser.contains("[]"));
        assert!(!ser.contains("should-not-emit"));
        assert!(ser.contains("Child\n\t@line1 line2\n"));
    }
}
