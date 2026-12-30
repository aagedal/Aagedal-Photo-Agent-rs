use crate::pdf::{PdfDocument, PdfFont, PdfPageFormat};
use crate::templates::app_config_dir;
use anyhow::{Result, anyhow};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// A single member (athlete, coach, official, or subject) on a team / assignment roster.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TeamMember {
    /// Jersey, bib, or seat number (optional — e.g. "9", "10", "GK", or empty for staff).
    pub number: String,
    /// Full display name written into IPTC `PersonInImage` / captions.
    pub name: String,
    /// Optional position, role, or title (e.g. "Forward", "Head Coach", "Spokesperson").
    pub role: String,
    /// Optional explicit code replacement shortcut (e.g. "haaland" or "nor9").
    /// When empty, `<team.short_code><number>` is automatically recognized.
    pub code: String,
}

impl TeamMember {
    /// Effective shortcut code for fast lookup (e.g. `nor9`).
    pub fn effective_code(&self, team_short_code: &str) -> String {
        let explicit = self.code.trim();
        if !explicit.is_empty() {
            return explicit.to_ascii_lowercase();
        }
        let sc = team_short_code.trim().to_ascii_lowercase();
        let num = self.number.trim().to_ascii_lowercase();
        if !sc.is_empty() && !num.is_empty() {
            format!("{sc}{num}")
        } else if !num.is_empty() {
            format!("#{num}")
        } else {
            String::new()
        }
    }
}

/// A managed sports team, organization, or recurring assignment roster.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Team {
    pub id: String,
    pub name: String,
    /// Short 2–5 character team prefix for rapid code lookup (e.g. "NOR", "RBK", "BOD").
    pub short_code: String,
    /// Sport, league, or editorial category (e.g. "Football", "Handball", "Politics").
    pub category: String,
    /// Optional organization stamped into IPTC `OrganisationInImage` when applying team metadata.
    pub organization: String,
    /// Optional keywords associated with this team.
    pub default_keywords: Vec<String>,
    /// Kit/jersey primary swatch color as RGB hex (e.g. `0x2563eb`). Used in Match Setup & Roster PDF.
    #[serde(default = "default_kit_color_hex")]
    pub kit_color_hex: u32,
    pub members: Vec<TeamMember>,
}

fn default_kit_color_hex() -> u32 {
    0x2563eb
}

/// A resolved roster member along with its owning team context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMemberMatch {
    pub team_id: String,
    pub team_name: String,
    pub team_short_code: String,
    pub organization: String,
    pub is_active_team: bool,
    pub member: TeamMember,
}

impl TeamMemberMatch {
    /// Compact label for autocomplete rows, e.g. `#9 Erling Braut Haaland (NOR)`.
    pub fn display_label(&self) -> String {
        let num = if self.member.number.trim().is_empty() {
            String::new()
        } else {
            format!("#{} ", self.member.number.trim())
        };
        let tag = if !self.team_short_code.trim().is_empty() {
            format!(" ({})", self.team_short_code.trim())
        } else if !self.team_name.trim().is_empty() {
            format!(" ({})", self.team_name.trim())
        } else {
            String::new()
        };
        format!("{num}{}{tag}", self.member.name)
    }
}

/// Persistent collection of teams and active assignment rosters stored in `app_config_dir()/teams.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TeamStore {
    pub teams: Vec<Team>,
    /// Team IDs currently pinned as active for the assignment (e.g. Home & Away teams).
    /// Bare jersey lookups like `9` or `#9` resolve against active teams first.
    pub active_team_ids: Vec<String>,
}

impl TeamStore {
    pub fn is_active(&self, team_id: &str) -> bool {
        self.active_team_ids.iter().any(|id| id == team_id)
    }

    pub fn toggle_active(&mut self, team_id: &str) -> bool {
        if let Some(pos) = self.active_team_ids.iter().position(|id| id == team_id) {
            self.active_team_ids.remove(pos);
            false
        } else {
            if self.teams.iter().any(|t| t.id == team_id) {
                self.active_team_ids.push(team_id.to_string());
                return true;
            }
            false
        }
    }

    pub fn active_teams(&self) -> Vec<&Team> {
        self.teams
            .iter()
            .filter(|t| self.is_active(&t.id))
            .collect()
    }

    /// Group all teams by sport/category (case-insensitive normalized, PR #149).
    pub fn teams_grouped_by_sport(&self) -> std::collections::BTreeMap<String, Vec<&Team>> {
        let mut groups: std::collections::BTreeMap<String, Vec<&Team>> =
            std::collections::BTreeMap::new();
        for team in &self.teams {
            let key = if team.category.trim().is_empty() {
                "Uncategorized".to_string()
            } else {
                team.category.trim().to_string()
            };
            groups.entry(key).or_default().push(team);
        }
        groups
    }

    /// Export one or more teams as a portable JSON `TeamLibraryBundle` for sharing with colleagues (PR #149).
    pub fn export_bundle_json(&self, team_ids: Option<&[String]>) -> anyhow::Result<String> {
        let teams: Vec<Team> = match team_ids {
            Some(ids) => self
                .teams
                .iter()
                .filter(|t| ids.iter().any(|id| id == &t.id))
                .cloned()
                .collect(),
            None => self.teams.clone(),
        };
        let bundle = TeamLibraryBundle {
            schema_version: 1,
            teams,
        };
        Ok(serde_json::to_string_pretty(&bundle)?)
    }

    /// Import a `TeamLibraryBundle` JSON string with conflict resolution (`replace_existing`:
    /// overwrite matching team name/short_code, or `false`: skip conflicting existing teams).
    /// Returns `(imported_count, skipped_count)`.
    pub fn import_bundle_json(
        &mut self,
        json: &str,
        replace_existing: bool,
    ) -> anyhow::Result<(usize, usize)> {
        let bundle: TeamLibraryBundle = serde_json::from_str(json)?;
        let mut imported = 0usize;
        let mut skipped = 0usize;
        for incoming in bundle.teams {
            if incoming.name.trim().is_empty() {
                continue;
            }
            let existing_pos = self.teams.iter().position(|t| {
                t.name.eq_ignore_ascii_case(incoming.name.trim())
                    || (!incoming.short_code.trim().is_empty()
                        && t.short_code
                            .eq_ignore_ascii_case(incoming.short_code.trim()))
            });
            match existing_pos {
                Some(pos) if replace_existing => {
                    let keep_id = self.teams[pos].id.clone();
                    let mut updated = incoming;
                    updated.id = keep_id;
                    self.teams[pos] = updated;
                    imported += 1;
                }
                Some(_) => {
                    skipped += 1;
                }
                None => {
                    let mut created = incoming;
                    if created.id.trim().is_empty()
                        || self.teams.iter().any(|t| t.id == created.id)
                    {
                        created.id = format!(
                            "team-imp-{}-{}",
                            self.teams.len() + 1,
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_millis())
                                .unwrap_or(0)
                        );
                    }
                    self.teams.push(created);
                    imported += 1;
                }
            }
        }
        Ok((imported, skipped))
    }
}

/// Portable multi-team JSON bundle for sharing team rosters between colleagues (PR #149).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TeamLibraryBundle {
    pub schema_version: u32,
    pub teams: Vec<Team>,
}

impl Default for TeamLibraryBundle {
    fn default() -> Self {
        Self {
            schema_version: 1,
            teams: Vec::new(),
        }
    }
}

impl TeamStore {

    /// Create a new team with a unique ID and return its ID.
    pub fn create_team(
        &mut self,
        name: String,
        short_code: String,
        category: String,
        organization: String,
    ) -> String {
        let base: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let base = if base.is_empty() {
            "team".to_string()
        } else {
            base
        };
        let mut id = base.clone();
        let mut n = 2usize;
        while self.teams.iter().any(|t| t.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        let sc = short_code.trim().to_ascii_uppercase();
        self.teams.push(Team {
            id: id.clone(),
            name: name.trim().to_string(),
            short_code: sc,
            category: category.trim().to_string(),
            organization: organization.trim().to_string(),
            default_keywords: Vec::new(),
            kit_color_hex: default_kit_color_hex(),
            members: Vec::new(),
        });
        id
    }

    pub fn delete_team(&mut self, team_id: &str) -> bool {
        let before = self.teams.len();
        self.teams.retain(|t| t.id != team_id);
        self.active_team_ids.retain(|id| id != team_id);
        self.teams.len() != before
    }

    /// Add or update a member on `team_id` (deduplicating by case-insensitive name).
    pub fn upsert_member(&mut self, team_id: &str, member: TeamMember) -> bool {
        let name = member.name.trim();
        if name.is_empty() {
            return false;
        }
        let Some(team) = self.teams.iter_mut().find(|t| t.id == team_id) else {
            return false;
        };
        let clean = TeamMember {
            number: member.number.trim().to_string(),
            name: name.to_string(),
            role: member.role.trim().to_string(),
            code: member.code.trim().to_string(),
        };
        if let Some(existing) = team
            .members
            .iter_mut()
            .find(|m| m.name.eq_ignore_ascii_case(name))
        {
            *existing = clean;
        } else {
            team.members.push(clean);
            sort_roster(&mut team.members);
        }
        true
    }

    pub fn remove_member(&mut self, team_id: &str, index: usize) -> bool {
        let Some(team) = self.teams.iter_mut().find(|t| t.id == team_id) else {
            return false;
        };
        if index < team.members.len() {
            team.members.remove(index);
            true
        } else {
            false
        }
    }

    /// Parse multiline roster text and import all valid entries into `team_id`.
    /// Returns the number of imported/updated members.
    pub fn import_roster_text(&mut self, team_id: &str, raw: &str) -> usize {
        let parsed = parse_roster_lines(raw);
        let mut count = 0;
        for m in parsed {
            if self.upsert_member(team_id, m) {
                count += 1;
            }
        }
        count
    }

    /// Resolve a quick roster code such as `nor9`, `#9`, `9`, or an explicit member `code`.
    /// Active teams are prioritized over inactive teams.
    pub fn lookup_code(&self, raw_input: &str) -> Option<TeamMemberMatch> {
        let q = raw_input.trim();
        if q.is_empty() {
            return None;
        }
        let q_lower = q.to_ascii_lowercase();
        let bare_num = q_lower.strip_prefix('#').unwrap_or(&q_lower);
        let is_number_query =
            q.starts_with('#') || (!bare_num.is_empty() && bare_num.chars().all(|c| c.is_ascii_digit()));

        // Pass 1: active teams first, Pass 2: all other teams
        for active_only in [true, false] {
            for team in &self.teams {
                let active = self.is_active(&team.id);
                if active != active_only {
                    continue;
                }
                let sc = team.short_code.trim().to_ascii_lowercase();
                for m in &team.members {
                    // Explicit code match
                    if !m.code.trim().is_empty() && m.code.trim().eq_ignore_ascii_case(q) {
                        return Some(self.make_match(team, active, m));
                    }
                    // <short_code><number> or <short_code>-<number> or <short_code> <number>
                    let num = m.number.trim().to_ascii_lowercase();
                    if !sc.is_empty() && !num.is_empty() {
                        if q_lower == format!("{sc}{num}")
                            || q_lower == format!("{sc}-{num}")
                            || q_lower == format!("{sc} {num}")
                        {
                            return Some(self.make_match(team, active, m));
                        }
                    }
                    // Bare jersey number (`9` or `#9`) — only auto-resolve from active teams
                    // (or if there is only one team total)
                    if is_number_query
                        && !num.is_empty()
                        && num == bare_num
                        && (active || self.active_team_ids.is_empty() && self.teams.len() == 1)
                    {
                        return Some(self.make_match(team, active, m));
                    }
                }
            }
        }
        None
    }

    /// Search team members for live autocomplete (Person Shown & Face Cluster renaming).
    /// Prioritizes active teams and exact code/number prefix matches.
    pub fn search_members(&self, query: &str, limit: usize) -> Vec<TeamMemberMatch> {
        let q = query.trim().to_ascii_lowercase();
        let q_no_hash = q.strip_prefix('#').unwrap_or(&q);
        let mut scored: Vec<(u8, TeamMemberMatch)> = Vec::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        for team in &self.teams {
            let active = self.is_active(&team.id);
            let sc = team.short_code.trim().to_ascii_lowercase();
            let team_name_lc = team.name.to_ascii_lowercase();

            for m in &team.members {
                let name_lc = m.name.to_ascii_lowercase();
                let num_lc = m.number.trim().to_ascii_lowercase();
                let eff_code = m.effective_code(&team.short_code);

                let rank = if q.is_empty() {
                    if active { 1 } else { 5 }
                } else if !eff_code.is_empty() && eff_code == q {
                    0
                } else if !num_lc.is_empty() && num_lc == q_no_hash {
                    if active { 0 } else { 2 }
                } else if (!eff_code.is_empty() && eff_code.starts_with(&q))
                    || name_lc.starts_with(&q)
                {
                    if active { 1 } else { 3 }
                } else if name_lc.contains(&q)
                    || (!sc.is_empty() && sc.contains(&q))
                    || team_name_lc.contains(&q)
                    || m.role.to_ascii_lowercase().contains(&q)
                {
                    if active { 2 } else { 4 }
                } else {
                    continue;
                };

                let dedup_key = format!("{}::{}", team.id, name_lc);
                if seen_names.insert(dedup_key) {
                    scored.push((rank, self.make_match(team, active, m)));
                }
            }
        }

        scored.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.is_active_team.cmp(&a.1.is_active_team))
                .then_with(|| {
                    parse_number_key(&a.1.member.number).cmp(&parse_number_key(&b.1.member.number))
                })
                .then_with(|| a.1.member.name.cmp(&b.1.member.name))
        });
        scored.truncate(limit);
        scored.into_iter().map(|(_, m)| m).collect()
    }

    /// Expand Photo Mechanic-style `\code\` inline roster replacements inside captions/headlines.
    /// E.g. `\nor9\ celebrates after scoring` -> `Erling Braut Haaland celebrates after scoring`.
    pub fn expand_inline_codes(&self, input: &str) -> String {
        if !input.contains('\\') {
            return input.to_string();
        }
        let mut out = String::with_capacity(input.len());
        let mut rest = input;
        while let Some(start) = rest.find('\\') {
            out.push_str(&rest[..start]);
            let after_start = &rest[start + 1..];
            if let Some(end) = after_start.find('\\') {
                let token = &after_start[..end];
                if !token.is_empty()
                    && !token.contains('\n')
                    && let Some(matched) = self.lookup_code(token)
                {
                    out.push_str(&matched.member.name);
                } else {
                    out.push('\\');
                    out.push_str(token);
                    out.push('\\');
                }
                rest = &after_start[end + 1..];
            } else {
                out.push_str(&rest[start..]);
                return out;
            }
        }
        out.push_str(rest);
        out
    }

    /// Export a team's roster as Photo Mechanic-compatible TSV (`code\tFull Name`).
    pub fn export_team_tsv(&self, team_id: &str) -> Option<String> {
        let team = self.teams.iter().find(|t| t.id == team_id)?;
        let mut lines = Vec::with_capacity(team.members.len() + 1);
        lines.push(format!("# {} ({})", team.name, team.short_code));
        for m in &team.members {
            let code = m.effective_code(&team.short_code);
            let role_part = if m.role.trim().is_empty() {
                String::new()
            } else {
                format!("\t{}", m.role.trim())
            };
            lines.push(format!("{code}\t{}{role_part}", m.name));
        }
        Some(lines.join("\n"))
    }

    fn make_match(&self, team: &Team, active: bool, member: &TeamMember) -> TeamMemberMatch {
        TeamMemberMatch {
            team_id: team.id.clone(),
            team_name: team.name.clone(),
            team_short_code: team.short_code.clone(),
            organization: team.organization.clone(),
            is_active_team: active,
            member: member.clone(),
        }
    }
}

fn parse_number_key(s: &str) -> (u8, u32, String) {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        (2, u32::MAX, String::new())
    } else if let Ok(n) = trimmed.parse::<u32>() {
        (0, n, trimmed.to_string())
    } else {
        (1, u32::MAX, trimmed.to_ascii_lowercase())
    }
}

pub fn sort_roster(members: &mut [TeamMember]) {
    members.sort_by(|a, b| {
        parse_number_key(&a.number)
            .cmp(&parse_number_key(&b.number))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
}

/// Parse multiline roster text supporting common sports & editorial formats:
/// - `9\tErling Braut Haaland\tForward` (TSV / Photo Mechanic)
/// - `nor9\tErling Braut Haaland` (code-replacement TSV)
/// - `9, Erling Braut Haaland, Forward` (CSV)
/// - `9; Erling Braut Haaland; Forward` (semicolon CSV)
/// - `#9 - Erling Braut Haaland (Forward)` or `9 Erling Braut Haaland`
pub fn parse_roster_lines(raw: &str) -> Vec<TeamMember> {
    let mut out = Vec::new();
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    for line in raw.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        // Treat `# ...` as comment only when followed by space or non-digit (so `#9 Name` still parses!)
        if let Some(after_hash) = trimmed.strip_prefix('#') {
            let first = after_hash.chars().next();
            if !first.map(|c| c.is_ascii_digit()).unwrap_or(false) {
                continue;
            }
        }

        // Delimited formats: TSV, CSV, or semicolon
        let delim = if trimmed.contains('\t') {
            Some('\t')
        } else if trimmed.contains(';') {
            Some(';')
        } else if trimmed.contains(',') {
            Some(',')
        } else {
            None
        };

        if let Some(sep) = delim {
            let parts: Vec<&str> = trimmed.split(sep).map(str::trim).collect();
            if parts.len() >= 2 && !parts[1].is_empty() {
                let first = parts[0].trim_start_matches('#');
                let role = parts.get(2).copied().unwrap_or("").to_string();
                let (number, code) = if !first.is_empty()
                    && first.chars().all(|c| c.is_ascii_digit())
                {
                    (first.to_string(), String::new())
                } else if !first.is_empty() && first.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                    // Could be a Photo Mechanic code like `nor9` — extract trailing digits as number too
                    let digits: String = first
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_digit())
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    (digits, first.to_string())
                } else {
                    (String::new(), String::new())
                };
                out.push(TeamMember {
                    number,
                    name: parts[1].to_string(),
                    role,
                    code,
                });
                continue;
            }
        }

        // Space-separated format: `#9 - Erling Braut Haaland (Forward)` or `9 Erling Braut Haaland`
        let cleaned = trimmed.trim_start_matches('#').trim();
        let mut tokens = cleaned.splitn(2, char::is_whitespace);
        let first = tokens.next().unwrap_or("");
        let rest = tokens
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches('-')
            .trim_start_matches('–')
            .trim();

        let (number, mut name_raw) = if !rest.is_empty()
            && first.len() <= 4
            && first.chars().all(|c| c.is_ascii_digit())
        {
            (first.to_string(), rest.to_string())
        } else {
            (String::new(), cleaned.to_string())
        };

        // Extract optional trailing `(Role)`
        let mut role = String::new();
        if name_raw.ends_with(')')
            && let Some(open) = name_raw.rfind('(')
        {
            let inside = name_raw[open + 1..name_raw.len() - 1].trim().to_string();
            let before = name_raw[..open].trim().to_string();
            if !before.is_empty() && !inside.is_empty() {
                role = inside;
                name_raw = before;
            }
        }

        if !name_raw.is_empty() {
            out.push(TeamMember {
                number,
                name: name_raw,
                role,
                code: String::new(),
            });
        }
    }
    out
}

pub fn default_team_store() -> TeamStore {
    let nor = Team {
        id: "norway-mens".to_string(),
        name: "Norway National Team".to_string(),
        short_code: "NOR".to_string(),
        category: "Football".to_string(),
        organization: "Norges Fotballforbund".to_string(),
        default_keywords: vec![
            "football".to_string(),
            "norway".to_string(),
            "landslaget".to_string(),
        ],
        kit_color_hex: 0xdc2626,
        members: vec![
            TeamMember {
                number: "1".into(),
                name: "Ørjan Håskjold Nyland".into(),
                role: "Goalkeeper".into(),
                code: String::new(),
            },
            TeamMember {
                number: "8".into(),
                name: "Sander Berge".into(),
                role: "Midfielder".into(),
                code: String::new(),
            },
            TeamMember {
                number: "9".into(),
                name: "Erling Braut Haaland".into(),
                role: "Forward".into(),
                code: String::new(),
            },
            TeamMember {
                number: "10".into(),
                name: "Martin Ødegaard".into(),
                role: "Midfielder (C)".into(),
                code: String::new(),
            },
            TeamMember {
                number: "11".into(),
                name: "Alexander Sørloth".into(),
                role: "Forward".into(),
                code: String::new(),
            },
            TeamMember {
                number: "20".into(),
                name: "Antonio Nusa".into(),
                role: "Winger".into(),
                code: String::new(),
            },
        ],
    };

    let press = Team {
        id: "editorial-press".to_string(),
        name: "Editorial & Event VIPs".to_string(),
        short_code: "VIP".to_string(),
        category: "Editorial".to_string(),
        organization: String::new(),
        default_keywords: vec!["editorial".to_string(), "press".to_string()],
        kit_color_hex: 0x2563eb,
        members: vec![
            TeamMember {
                number: "1".into(),
                name: "Anna Berg".into(),
                role: "Keynote Speaker".into(),
                code: String::new(),
            },
            TeamMember {
                number: "2".into(),
                name: "Jonathan Holm".into(),
                role: "Host".into(),
                code: String::new(),
            },
        ],
    };

    TeamStore {
        teams: vec![nor, press],
        active_team_ids: vec!["norway-mens".to_string()],
    }
}

pub fn load_team_store() -> TeamStore {
    let path = app_config_dir().join("teams.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(store) = serde_json::from_str::<TeamStore>(&text)
    {
        return store;
    }
    default_team_store()
}

pub fn save_team_store(store: &TeamStore) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(store) {
        let _ = std::fs::write(dir.join("teams.json"), json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiple_roster_formats() {
        let input = "\
# Comment line
9\tErling Braut Haaland\tForward
10, Martin Ødegaard, Midfielder
#11 - Alexander Sørloth (Forward)
nor20\tAntonio Nusa\tWinger
8 Sander Berge
Ståle Solbakken (Head Coach)
";
        let members = parse_roster_lines(input);
        assert_eq!(members.len(), 6);
        assert_eq!(members[0].number, "9");
        assert_eq!(members[0].name, "Erling Braut Haaland");
        assert_eq!(members[0].role, "Forward");
        assert_eq!(members[1].number, "10");
        assert_eq!(members[1].name, "Martin Ødegaard");
        assert_eq!(members[2].number, "11");
        assert_eq!(members[2].name, "Alexander Sørloth");
        assert_eq!(members[2].role, "Forward");
        assert_eq!(members[3].number, "20");
        assert_eq!(members[3].code, "nor20");
        assert_eq!(members[4].number, "8");
        assert_eq!(members[4].name, "Sander Berge");
        assert_eq!(members[5].number, "");
        assert_eq!(members[5].name, "Ståle Solbakken");
        assert_eq!(members[5].role, "Head Coach");
    }

    #[test]
    fn lookup_search_and_inline_code_expansion_work() {
        let store = default_team_store();

        // Active team bare number + short code lookups
        let m1 = store.lookup_code("9").expect("bare number resolves on active team");
        assert_eq!(m1.member.name, "Erling Braut Haaland");
        let m2 = store.lookup_code("nor10").expect("short_code+number resolves");
        assert_eq!(m2.member.name, "Martin Ødegaard");
        let m3 = store.lookup_code("vip1").expect("inactive team short_code resolves");
        assert_eq!(m3.member.name, "Anna Berg");

        // Inline Photo Mechanic style \code\ expansion
        let expanded = store.expand_inline_codes(
            "\\nor9\\ and \\nor10\\ celebrate; \\unknown\\ stays untouched.",
        );
        assert_eq!(
            expanded,
            "Erling Braut Haaland and Martin Ødegaard celebrate; \\unknown\\ stays untouched."
        );

        // Search prioritizes active team
        let hits = store.search_members("1", 5);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].team_short_code, "NOR");
        assert_eq!(hits[0].member.number, "1");
    }

    #[test]
    fn create_import_toggle_and_export_roundtrip() {
        let mut store = TeamStore::default();
        let tid = store.create_team(
            "Rosenborg BK".into(),
            "rbk".into(),
            "Football".into(),
            "Rosenborg Ballklub".into(),
        );
        assert_eq!(store.teams[0].short_code, "RBK");
        assert!(store.toggle_active(&tid));
        assert!(store.is_active(&tid));

        let imported = store.import_roster_text(&tid, "11, Ole Sæter, Forward\n1, Sander Tangvik, GK");
        assert_eq!(imported, 2);
        assert_eq!(store.teams[0].members[0].number, "1");
        assert_eq!(store.teams[0].members[1].number, "11");

        let tsv = store.export_team_tsv(&tid).unwrap();
        assert!(tsv.contains("rbk1\tSander Tangvik\tGK"));
        assert!(tsv.contains("rbk11\tOle Sæter\tForward"));

        assert!(store.delete_team(&tid));
        assert!(store.teams.is_empty());
        assert!(store.active_team_ids.is_empty());
    }

    #[test]
    fn parse_roster_lines_strips_utf8_bom() {
        let raw = "\u{feff}9\tErling Braut Haaland\tForward\n10\tMartin Ødegaard\tMidfielder\n";
        let members = parse_roster_lines(raw);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].number, "9");
        assert_eq!(members[0].name, "Erling Braut Haaland");
        assert_eq!(members[0].role, "Forward");
        assert_eq!(members[1].number, "10");
    }

    #[test]
    fn team_bundle_json_export_import_and_sport_grouping() {
        let mut src = TeamStore::default();
        let t1 = src.create_team(
            "Norway".to_string(),
            "NOR".to_string(),
            "Football".to_string(),
            "NFF".to_string(),
        );
        src.import_roster_text(&t1, "9\tErling Haaland\tForward");
        src.create_team(
            "Vipers".to_string(),
            "VIP".to_string(),
            "Handball".to_string(),
            "NHF".to_string(),
        );

        let grouped = src.teams_grouped_by_sport();
        assert_eq!(grouped.get("Football").map(|v| v.len()), Some(1));
        assert_eq!(grouped.get("Handball").map(|v| v.len()), Some(1));

        let json = src.export_bundle_json(None).unwrap();
        let mut dst = TeamStore::default();
        dst.create_team(
            "Norway".to_string(),
            "NOR".to_string(),
            "Football".to_string(),
            "Old".to_string(),
        );

        // Skip conflicting existing team, import new one
        let (imp, skip) = dst.import_bundle_json(&json, false).unwrap();
        assert_eq!((imp, skip), (1, 1));
        assert_eq!(dst.teams.len(), 2);

        // Replace existing updates Norway roster
        let (imp2, skip2) = dst.import_bundle_json(&json, true).unwrap();
        assert_eq!((imp2, skip2), (2, 0));
        assert_eq!(dst.teams[0].members.len(), 1);
    }

    #[test]
    fn mcp_get_and_update_team_round_trip_through_team_store() {
        use serde_json::json;
        let tmp = std::env::temp_dir().join(format!("apa_mcp_team_keys_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mut store = TeamStore::default();
        let tid = store.create_team("Rosenborg".into(), "RBK".into(), "Football".into(), String::new());
        store.import_roster_text(&tid, "9\tOle Sæter");
        std::fs::write(tmp.join("teams.json"), serde_json::to_string(&store).unwrap()).unwrap();

        let server = crate::mcp::McpServer::new(tmp.clone());
        let call = |name: &str, args: serde_json::Value| {
            server
                .handle_request(&json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": name, "arguments": args }
                }))
                .unwrap()
        };
        let got = call("get_team", json!({ "code": "rbk" }));
        assert_eq!(got["result"]["structuredContent"]["id"], tid.as_str());

        call(
            "update_team",
            json!({ "team_id": tid, "code": "rbk2", "sport": "Handball",
                    "members": [{ "number": 7, "name": "New Player" }] }),
        );
        let text = std::fs::read_to_string(tmp.join("teams.json")).unwrap();
        let reloaded: TeamStore = serde_json::from_str(&text).unwrap();
        assert_eq!(reloaded.teams[0].short_code, "RBK2");
        assert_eq!(reloaded.teams[0].category, "Handball");
        assert_eq!(reloaded.teams[0].members.len(), 1);
        assert_eq!(reloaded.teams[0].members[0].number, "7");
        assert_eq!(reloaded.teams[0].members[0].name, "New Player");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn match_setup_validation_persistence_and_roster_pdf_export_work() {
        let mut store = TeamStore::default();
        let home_id = store.create_team(
            "Bodø/Glimt".into(),
            "BG".into(),
            "Football".into(),
            "Eliteserien".into(),
        );
        let away_id = store.create_team(
            "Rosenborg".into(),
            "RBK".into(),
            "Football".into(),
            "Eliteserien".into(),
        );
        store.teams[0].kit_color_hex = 0xeab308;
        let mut lines = String::new();
        for n in 1..=36 {
            lines.push_str(&format!("{n}\tPlayer {n}\tMidfielder\n"));
        }
        store.import_roster_text(&home_id, &lines);

        // Same team for Home & Away must be rejected
        let bad = MatchSetupConfig {
            mode: MatchSetupMode::TeamMatch,
            home_team_id: Some(home_id.clone()),
            away_team_id: Some(home_id.clone()),
            event_team_id: None,
        };
        assert!(bad.validate(&store).is_err());

        let good = MatchSetupConfig {
            mode: MatchSetupMode::TeamMatch,
            home_team_id: Some(home_id.clone()),
            away_team_id: Some(away_id.clone()),
            event_team_id: None,
        };
        good.validate(&store).unwrap();
        good.apply_active_teams(&mut store);
        assert_eq!(store.active_team_ids, vec![home_id.clone(), away_id.clone()]);

        // Per-folder persistence round-trip
        let tmp = std::env::temp_dir().join("apa_match_setup_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        save_folder_match_setup(&tmp, &good).unwrap();
        let loaded = load_folder_match_setup(&tmp).unwrap();
        assert_eq!(loaded, good);
        let _ = std::fs::remove_dir_all(&tmp);

        // Multi-page A4 2-column Roster PDF with embedded face thumbnail
        let thumb = RgbImage::from_fn(24, 24, |_, _| image::Rgb([210, 175, 145]));
        let pdf = export_team_roster_pdf(&store.teams[0], "2026-12-26", |m| {
            (m.number == "1").then(|| thumb.clone())
        })
        .unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.contains("36 players"));
        assert!(s.contains("/Subtype /Image"));
        assert!(s.ends_with("%%EOF\n"));
    }
}

// =============================================================================
// Per-Folder Match Setup (matching SwiftUI MatchSetupView)
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MatchSetupMode {
    #[default]
    TeamMatch,
    IndividualEvent,
}

impl MatchSetupMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::TeamMatch => "Team Match",
            Self::IndividualEvent => "Individual Event",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchSetupConfig {
    pub mode: MatchSetupMode,
    pub home_team_id: Option<String>,
    pub away_team_id: Option<String>,
    pub event_team_id: Option<String>,
}

impl MatchSetupConfig {
    pub fn validate(&self, store: &TeamStore) -> Result<()> {
        let valid = |id: &Option<String>| {
            id.as_deref()
                .is_some_and(|tid| store.teams.iter().any(|t| t.id == tid))
        };
        match self.mode {
            MatchSetupMode::TeamMatch => {
                let h = valid(&self.home_team_id);
                let a = valid(&self.away_team_id);
                if !h && !a {
                    return Err(anyhow!("Select at least one Home or Away team"));
                }
                if h && a && self.home_team_id == self.away_team_id {
                    return Err(anyhow!("Home and Away must be different teams"));
                }
                Ok(())
            }
            MatchSetupMode::IndividualEvent => {
                if !valid(&self.event_team_id) {
                    return Err(anyhow!("Select a startlist for the individual event"));
                }
                Ok(())
            }
        }
    }

    pub fn apply_active_teams(&self, store: &mut TeamStore) {
        let mut active = Vec::new();
        match self.mode {
            MatchSetupMode::TeamMatch => {
                if let Some(ref h) = self.home_team_id
                    && store.teams.iter().any(|t| &t.id == h)
                {
                    active.push(h.clone());
                }
                if let Some(ref a) = self.away_team_id
                    && store.teams.iter().any(|t| &t.id == a)
                    && !active.contains(a)
                {
                    active.push(a.clone());
                }
            }
            MatchSetupMode::IndividualEvent => {
                if let Some(ref e) = self.event_team_id
                    && store.teams.iter().any(|t| &t.id == e)
                {
                    active.push(e.clone());
                }
            }
        }
        store.active_team_ids = active;
    }
}

pub fn load_folder_match_setup(folder: &Path) -> Option<MatchSetupConfig> {
    let path = folder.join(".photo_metadata").join("match_setup.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

pub fn save_folder_match_setup(folder: &Path, cfg: &MatchSetupConfig) -> Result<()> {
    let dir = folder.join(".photo_metadata");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("match_setup.json");
    let json = serde_json::to_string_pretty(cfg)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

// =============================================================================
// Pure-Rust Roster PDF Exporter (matching SwiftUI RosterPDFExporter)
// =============================================================================

/// Render a team roster to an A4 2-column balanced PDF with team header, kit-color swatch,
/// alternating player rows, jersey numbers, names, roles, and optional embedded face thumbnails.
pub fn export_team_roster_pdf(
    team: &Team,
    exported_date: &str,
    face_thumb: impl Fn(&TeamMember) -> Option<RgbImage>,
) -> Result<Vec<u8>> {
    let mut players = team.members.clone();
    players.sort_by(|a, b| {
        let na = a.number.trim().parse::<u32>().ok();
        let nb = b.number.trim().parse::<u32>().ok();
        match (na, nb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.name.cmp(&b.name),
        }
    });

    let title = if team.name.trim().is_empty() {
        "Untitled Team"
    } else {
        team.name.trim()
    };
    let mut doc = PdfDocument::new(
        format!("{title} — Roster"),
        "Aagedal Photo Agent",
        "Aagedal Photo Agent Rust",
    );

    let margin = 48.0f32;
    let row_h = 38.0f32;
    let row_gap = 6.0f32;
    let gutter = 22.0f32;
    let pitch = row_h + row_gap;

    let ink = (0.11, 0.11, 0.12);
    let subtle = (0.45, 0.45, 0.47);
    let hairline = (0.82, 0.82, 0.84);
    let row_fill = (0.96, 0.96, 0.97);
    let row_fill_alt = (0.92, 0.92, 0.94);
    let placeholder_fill = (0.88, 0.88, 0.90);

    let swatch_rgb = (
        ((team.kit_color_hex >> 16) & 0xff) as f32 / 255.0,
        ((team.kit_color_hex >> 8) & 0xff) as f32 / 255.0,
        (team.kit_color_hex & 0xff) as f32 / 255.0,
    );

    let mut idx = 0usize;
    let mut is_first_page = true;

    while idx < players.len() || is_first_page {
        let page = doc.add_page(PdfPageFormat::A4);
        let (pw, ph) = doc.page_size(page);
        let content_w = pw - margin * 2.0;
        let col_w = (content_w - gutter) / 2.0;
        let mut body_top = ph - margin;

        if is_first_page {
            // Kit color swatch + bold title + subtitle + divider
            doc.fill_rounded_rect(page, margin, body_top - 22.0, 22.0, 22.0, 5.0, swatch_rgb);
            doc.stroke_rect(page, margin, body_top - 22.0, 22.0, 22.0, 0.8, hairline);
            let title_x = margin + 34.0;
            doc.draw_text(page, title, title_x, body_top - 18.0, PdfFont::Bold, 20.0, ink);
            let sub = format!(
                "{} player{}  ·  {}",
                players.len(),
                if players.len() == 1 { "" } else { "s" },
                exported_date
            );
            doc.draw_text(page, &sub, title_x, body_top - 36.0, PdfFont::Regular, 11.0, subtle);
            let line_y = body_top - 48.0;
            doc.draw_line(page, margin, line_y, margin + content_w, line_y, 1.0, hairline);
            body_top = line_y - 16.0;

            if players.is_empty() {
                doc.draw_text(
                    page,
                    "No players in this roster yet.",
                    margin,
                    body_top - 14.0,
                    PdfFont::Regular,
                    12.0,
                    subtle,
                );
            }
        }

        let cap_per_col = (((body_top - margin + row_gap) / pitch).floor() as usize).max(1);
        let count_this_page = (players.len() - idx).min(cap_per_col * 2);
        let left_rows = count_this_page.div_ceil(2);

        for k in 0..count_this_page {
            let col = if k < left_rows { 0 } else { 1 };
            let row_in_col = if col == 0 { k } else { k - left_rows };
            let x = margin + col as f32 * (col_w + gutter);
            let y_top = body_top - row_in_col as f32 * pitch;
            let y_bot = y_top - row_h;

            let bg = if row_in_col % 2 == 1 {
                row_fill_alt
            } else {
                row_fill
            };
            doc.fill_rounded_rect(page, x, y_bot, col_w, row_h, 6.0, bg);

            let inset = 5.0f32;
            let img_side = row_h - inset * 2.0;
            let img_x = x + inset;
            let img_y = y_bot + inset;

            let player = &players[idx];
            if let Some(rgb_img) = face_thumb(player)
                && let Ok(im_id) = doc.embed_rgb_image(&rgb_img, 85)
            {
                doc.draw_image_cover(page, im_id, img_x, img_y, img_side, img_side);
            } else {
                doc.fill_rounded_rect(page, img_x, img_y, img_side, img_side, 4.0, placeholder_fill);
            }

            let num_x = img_x + img_side + 8.0;
            let num_str = if player.number.trim().is_empty() {
                "—"
            } else {
                player.number.trim()
            };
            doc.draw_text(
                page,
                &format!("{num_str:>3}"),
                num_x,
                y_bot + 14.0,
                PdfFont::MonoBold,
                13.0,
                ink,
            );

            let name_x = num_x + 30.0;
            let pname = if player.name.trim().is_empty() {
                "—"
            } else {
                player.name.trim()
            };
            doc.draw_text(
                page,
                pname,
                name_x,
                if player.role.trim().is_empty() {
                    y_bot + 15.0
                } else {
                    y_bot + 20.0
                },
                PdfFont::Bold,
                11.0,
                ink,
            );
            if !player.role.trim().is_empty() {
                doc.draw_text(
                    page,
                    player.role.trim(),
                    name_x,
                    y_bot + 8.0,
                    PdfFont::Regular,
                    8.5,
                    subtle,
                );
            }
            idx += 1;
        }

        is_first_page = false;
    }

    Ok(doc.to_bytes())
}
