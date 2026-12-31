//! Values for the match metadata variables (SwiftUI `SportsMatchVariables`, PR #189), taken
//! from a folder's [`MatchRoster`]:
//!
//! - `{team1}` / `{team2}`: the teams' names (home, then away). In an individual event,
//!   `{team1}` is the start list and `{team2}` is empty.
//! - `{match}`: "Team 1 – Team 2", or the one team or start list that is set.
//! - `{teamCategory}`: women / men / mixed in English; `{teamCategory:nb}` etc. picks the
//!   delivery language (metadata stays in the data language, never the UI language).
//!
//! Like `(number)`, these are folder facts, resolved per image. They travel to the resolvers in
//! the per-photo custom variables map under reserved keys (see [`SportsMatchVariables::insert_into`]),
//! the same way the jersey number does, so every resolver signature stays unchanged. When the
//! values were not looked up (live editor paths) the tokens stay literal, as in SwiftUI.

use crate::match_roster::{MatchMode, MatchRoster};
use crate::teams::TeamCategory;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Reserved custom-variable keys. The leading control character keeps them apart from any name
/// a user can give a custom variable.
const TEAM1_KEY: &str = "\u{1}sportsMatch.team1";
const TEAM2_KEY: &str = "\u{1}sportsMatch.team2";
const CATEGORY_KEY: &str = "\u{1}sportsMatch.category";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SportsMatchVariables {
    pub team1: String,
    pub team2: String,
    pub category: Option<TeamCategory>,
}

impl SportsMatchVariables {
    pub const TEAM1_TOKEN: &'static str = "{team1}";
    pub const TEAM2_TOKEN: &'static str = "{team2}";
    pub const MATCH_TOKEN: &'static str = "{match}";
    pub const CATEGORY_TOKEN: &'static str = "{teamCategory}";

    /// Regex alternation (inside `{…}`) for every match token, shared with the template
    /// placeholder detector.
    pub const TOKEN_ALTERNATION: &'static str =
        r"team1|team2|match|teamCategory(?::[A-Za-z]{2,3}(?:[-_][A-Za-z]{2,4})?)?";

    pub fn new(team1: &str, team2: &str, category: Option<TeamCategory>) -> Self {
        Self { team1: team1.trim().to_string(), team2: team2.trim().to_string(), category }
    }

    /// From a folder's match setup; no setup gives empty values.
    pub fn from_roster(roster: Option<&MatchRoster>) -> Self {
        let Some(roster) = roster else {
            return Self::default();
        };
        let first = roster.home_team_snapshot.as_ref();
        let second = if roster.effective_mode() == MatchMode::Event {
            None
        } else {
            roster.away_team_snapshot.as_ref()
        };
        Self::new(
            first.map(|t| t.name.as_str()).unwrap_or(""),
            second.map(|t| t.name.as_str()).unwrap_or(""),
            first.and_then(|t| t.category).or_else(|| second.and_then(|t| t.category)),
        )
    }

    /// "Team 1 – Team 2" with an en dash, or whichever side is set.
    pub fn match_text(&self) -> String {
        match (self.team1.is_empty(), self.team2.is_empty()) {
            (false, false) => format!("{} – {}", self.team1, self.team2),
            (false, true) => self.team1.clone(),
            (true, false) => self.team2.clone(),
            (true, true) => String::new(),
        }
    }

    fn token_regex() -> &'static Regex {
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| {
            Regex::new(&format!(r"\{{(?:{})\}}", Self::TOKEN_ALTERNATION)).expect("valid regex")
        })
    }

    pub fn is_match_token(token: &str) -> bool {
        Self::token_regex().find(token).is_some_and(|m| m.start() == 0 && m.end() == token.len())
    }

    pub fn contains_token(text: &str) -> bool {
        text.contains('{') && Self::token_regex().is_match(text)
    }

    /// The value for a match token, or `None` when `token` is not one.
    pub fn value(&self, token: &str) -> Option<String> {
        match token {
            Self::TEAM1_TOKEN => Some(self.team1.clone()),
            Self::TEAM2_TOKEN => Some(self.team2.clone()),
            Self::MATCH_TOKEN => Some(self.match_text()),
            Self::CATEGORY_TOKEN => {
                Some(self.category.map(|c| c.metadata_word(None)).unwrap_or("").to_string())
            }
            _ => {
                let language = token.strip_prefix("{teamCategory:")?.strip_suffix('}')?;
                if !Self::is_match_token(token) {
                    return None;
                }
                Some(self.category.map(|c| c.metadata_word(Some(language))).unwrap_or("").to_string())
            }
        }
    }

    /// Replaces every match token in `text` (SwiftUI `resolving(in:)`; the app's resolvers go
    /// through [`Self::eval`]).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn resolving(&self, text: &str) -> String {
        if !Self::contains_token(text) {
            return text.to_string();
        }
        Self::token_regex()
            .replace_all(text, |caps: &regex::Captures<'_>| {
                let token = &caps[0];
                self.value(token).unwrap_or_else(|| token.to_string())
            })
            .into_owned()
    }

    /// Stores these values in a per-photo custom variables map so the template resolvers
    /// expand the match tokens.
    pub fn insert_into(&self, vars: &mut BTreeMap<String, String>) {
        vars.insert(TEAM1_KEY.to_string(), self.team1.clone());
        vars.insert(TEAM2_KEY.to_string(), self.team2.clone());
        vars.insert(
            CATEGORY_KEY.to_string(),
            self.category.map(|c| c.raw_value()).unwrap_or("").to_string(),
        );
    }

    /// The values stored by [`Self::insert_into`], or `None` when the match setup wasn't looked
    /// up (the tokens then stay literal).
    pub fn from_vars(vars: &BTreeMap<String, String>) -> Option<Self> {
        let team1 = vars.get(TEAM1_KEY)?;
        Some(Self {
            team1: team1.clone(),
            team2: vars.get(TEAM2_KEY).cloned().unwrap_or_default(),
            category: vars.get(CATEGORY_KEY).and_then(|c| TeamCategory::from_raw_value(c)),
        })
    }

    /// Whether a custom-variable key is one of the reserved match keys (hidden from listings).
    #[allow(dead_code)] // For listings of the per-photo map; the app lists `custom_vars` itself.
    pub fn is_reserved_key(key: &str) -> bool {
        key.starts_with("\u{1}sportsMatch.")
    }

    /// `eval_variable` hook: the value of `{name}` / `{name:fmt}` when it is a match token and
    /// the values were looked up.
    pub fn eval(name: &str, fmt: Option<&str>, vars: &BTreeMap<String, String>) -> Option<String> {
        if !matches!(name, "team1" | "team2" | "match" | "teamCategory") {
            return None;
        }
        let token = match fmt {
            Some(f) => format!("{{{name}:{f}}}"),
            None => format!("{{{name}}}"),
        };
        Self::from_vars(vars)?.value(&token)
    }
}

/// Whether any tracked span came from a match variable (SwiftUI `containsSportsMatchSpan`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn provenance_contains_match_span(prov: &crate::variable_provenance::FieldVariableProvenance) -> bool {
    prov.spans.iter().any(|s| SportsMatchVariables::is_match_token(&s.variable_token))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::{Team, TeamSport};
    use std::path::Path;

    fn roster(category: Option<TeamCategory>) -> MatchRoster {
        let mut norway = Team::new_blank("Norge");
        norway.sport = Some(TeamSport::Handball);
        norway.category = category;
        let mut montenegro = Team::new_blank("Montenegro ");
        montenegro.sport = Some(TeamSport::Handball);
        montenegro.category = category;
        let mut r = MatchRoster::new(Path::new("/tmp/match"));
        r.home_team_id = Some(norway.id.clone());
        r.away_team_id = Some(montenegro.id.clone());
        r.home_team_snapshot = Some(norway);
        r.away_team_snapshot = Some(montenegro);
        r.mode = Some(MatchMode::Team);
        r
    }

    /// SwiftUI `SportsMatchVariablesTests.resolvesFromRoster`.
    #[test]
    fn resolves_from_roster() {
        let values = SportsMatchVariables::from_roster(Some(&roster(Some(TeamCategory::Women))));
        assert_eq!(values.resolving("{team1}"), "Norge");
        assert_eq!(values.resolving("{team2}"), "Montenegro");
        assert_eq!(values.resolving("{match} ({teamCategory:nb})"), "Norge – Montenegro (kvinner)");
        assert_eq!(values.resolving("{teamCategory}"), "women");
        assert_eq!(values.resolving("{teamCategory:de} {unknown}"), "Frauen {unknown}");

        let unspecified = SportsMatchVariables::from_roster(Some(&roster(None)));
        assert_eq!(unspecified.resolving("{match}|{teamCategory}"), "Norge – Montenegro|");

        let mut start_list = Team::new_blank("Holmenkollstafetten");
        start_list.sport = Some(TeamSport::Athletics);
        start_list.category = Some(TeamCategory::Mixed);
        let mut event = MatchRoster::new(Path::new("/tmp/match"));
        event.home_team_snapshot = Some(start_list);
        event.mode = Some(MatchMode::Event);
        let event_values = SportsMatchVariables::from_roster(Some(&event));
        assert_eq!(event_values.match_text(), "Holmenkollstafetten");
        assert_eq!(event_values.team2, "");
        assert_eq!(event_values.resolving("{teamCategory:nb}"), "mixed");
        assert_eq!(SportsMatchVariables::from_roster(None).resolving("{match}{team1}"), "");
    }

    /// SwiftUI `SportsMatchVariablesTests.tokensAreRecognised` (token half).
    #[test]
    fn tokens_are_recognised() {
        for token in ["{team1}", "{team2}", "{match}", "{teamCategory}", "{teamCategory:nb}", "{teamCategory:nb-NO}"] {
            assert!(SportsMatchVariables::is_match_token(token), "{token}");
            assert!(SportsMatchVariables::contains_token(&format!("Caption {token}")));
        }
        assert!(!SportsMatchVariables::is_match_token("{team3}"));
        assert!(!SportsMatchVariables::is_match_token("{teamCategory:}"));
        assert!(!SportsMatchVariables::is_match_token("{Team1}"));
        assert!(!SportsMatchVariables::is_match_token("x{team1}"));
    }

    #[test]
    fn values_travel_in_the_custom_variables_map() {
        let mut vars = BTreeMap::new();
        assert_eq!(SportsMatchVariables::eval("team1", None, &vars), None);
        SportsMatchVariables::new("Norge", "Danmark", Some(TeamCategory::Men)).insert_into(&mut vars);
        assert_eq!(SportsMatchVariables::eval("match", None, &vars).as_deref(), Some("Norge – Danmark"));
        assert_eq!(SportsMatchVariables::eval("teamCategory", Some("nb"), &vars).as_deref(), Some("menn"));
        assert_eq!(SportsMatchVariables::eval("teamCategory", Some("x1"), &vars), None);
        assert_eq!(SportsMatchVariables::eval("filename", None, &vars), None);
        assert!(vars.keys().all(|k| SportsMatchVariables::is_reserved_key(k)));
    }
    /// SwiftUI `SportsMatchVariablesTests.tokensAreRecognised` (detector half).
    #[test]
    fn templates_treat_match_tokens_as_variables_not_typos() {
        let custom = BTreeMap::new();
        for token in ["{team1}", "{team2}", "{match}", "{teamCategory}", "{teamCategory:nb}", "{teamCategory:nb-NO}"] {
            assert!(crate::metadata_validation::contains_placeholder(&format!("Caption {token}")));
            assert!(crate::templates::unrecognized_variable_tokens(token, &custom).is_empty(), "{token}");
        }
        assert_eq!(crate::templates::unrecognized_variable_tokens("{team3}", &custom), vec!["{team3}"]);
    }

    /// SwiftUI `SportsMatchVariablesTests.spanResolver`.
    #[test]
    fn span_resolver_writes_match_values_with_provenance_and_keeps_the_token_when_not_looked_up() {
        use crate::metadata::{PhotoMetadata, TechnicalMeta};
        use crate::variable_provenance::{
            VariableListSeparatorSettings, VariableSpanResolutionContext, VariableSpanResolver,
        };
        use std::collections::HashMap;
        struct Fixture {
            metadata: PhotoMetadata,
            technical: TechnicalMeta,
            titles: HashMap<String, String>,
            seps: VariableListSeparatorSettings,
        }
        impl Fixture {
            fn ctx<'a>(&'a self, vars: &'a BTreeMap<String, String>) -> VariableSpanResolutionContext<'a> {
                VariableSpanResolutionContext {
                    photo_path: Path::new("/tmp/match/a.jpg"),
                    metadata: &self.metadata,
                    technical: &self.technical,
                    custom_vars: vars,
                    sequence_index: 1,
                    initials: "",
                    voice_memo_transcript: None,
                    person_titles: &self.titles,
                    list_separators: &self.seps,
                    global_affixes: &[],
                    field_affix_overrides: None,
                    apply_affixes: false,
                    template_name: None,
                    recompute_point_in_time_tokens: false,
                }
            }
        }
        let fixture = Fixture {
            metadata: PhotoMetadata::default(),
            technical: TechnicalMeta::default(),
            titles: HashMap::new(),
            seps: VariableListSeparatorSettings::default(),
        };
        let ctx_with = |vars| fixture.ctx(vars);
        let mut looked_up = BTreeMap::new();
        SportsMatchVariables::from_roster(Some(&roster(Some(TeamCategory::Women)))).insert_into(&mut looked_up);
        let (text, prov) = VariableSpanResolver::resolve_template("{match}, {teamCategory:nb}", &ctx_with(&looked_up));
        assert_eq!(text, "Norge – Montenegro, kvinner");
        assert_eq!(
            prov.spans.iter().map(|s| s.variable_token.as_str()).collect::<Vec<_>>(),
            ["{match}", "{teamCategory:nb}"]
        );
        assert!(provenance_contains_match_span(&prov));

        let not_looked_up = BTreeMap::new();
        assert_eq!(VariableSpanResolver::resolve_template("{team1}", &ctx_with(&not_looked_up)).0, "{team1}");

        // A later change of teams makes the span stale only when the setup was looked up.
        let span = &prov.spans[0];
        let mut changed = BTreeMap::new();
        SportsMatchVariables::new("Norge", "Danmark", Some(TeamCategory::Women)).insert_into(&mut changed);
        assert!(VariableSpanResolver::evaluate_staleness(span, &ctx_with(&changed)).is_stale());
        assert!(!VariableSpanResolver::evaluate_staleness(span, &ctx_with(&not_looked_up)).is_stale());

        // Re-processing without the setup keeps the span's value.
        let (kept, _) = VariableSpanResolver::reprocess(&text, Some(&prov), &ctx_with(&not_looked_up));
        assert_eq!(kept, "Norge – Montenegro, kvinner");
        let (updated, _) = VariableSpanResolver::reprocess(&text, Some(&prov), &ctx_with(&changed));
        assert_eq!(updated, "Norge – Danmark, kvinner");
    }

    /// SwiftUI `SportsMatchVariablesTests.interpolatorResolvesFields`: a template resolves the
    /// match variables in every text field, lists included.
    #[test]
    fn template_apply_resolves_match_variables_in_every_text_field() {
        use crate::metadata::{PhotoMetadata, TechnicalMeta};
        let mut template = crate::templates::MetadataTemplate::default();
        template.headline = "{match}".to_string();
        template.event = "Handball {teamCategory}".to_string();
        template.keywords = vec!["{team1}".to_string(), "{team2}".to_string()];
        template.process_instantly = true;
        let mut vars = BTreeMap::new();
        SportsMatchVariables::from_roster(Some(&roster(Some(TeamCategory::Women)))).insert_into(&mut vars);
        let mut target = PhotoMetadata::default();
        template.apply_to(&mut target, Path::new("/tmp/match/a.jpg"), &TechnicalMeta::default(), &vars, 1);
        assert_eq!(target.headline, "Norge – Montenegro");
        assert_eq!(target.event, "Handball women");
        assert_eq!(target.keywords, ["Norge", "Montenegro"]);
    }
}
