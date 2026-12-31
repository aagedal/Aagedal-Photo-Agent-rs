//! S18: a planned mission's match setup seeds a folder's `.face_data/match_roster.json`, so
//! jersey and bib recognition is ready as soon as photos land (SwiftUI
//! `MissionMatchConfiguration.makeMatchRoster(for:)` @ 8fce56c6 and its callers).
//!
//! When the roster is written, as in SwiftUI:
//! - linking a folder to a mission: overwrite (`MissionEditorPanelView.browseAndLinkFolder`,
//!   `ContentView.linkMissionToCurrentFolder`);
//! - ingest: only folders that had no roster (`ImportViewModel`; Rust seeds after copying, and a
//!   folder without a roster then still had none before the ingest);
//! - relocating a linked folder: overwrite (`MissionPlanStore.relocateLinkedFolder`);
//! - every mission edit, debounced 250 ms, to every existing linked folder, with its
//!   `mission_context.json`: overwrite (`MissionPlanStore.scheduleLinkedFolderSync`). Rust
//!   notices edits when the store is saved, see [`note_saved`].
//!
//! A roster needs a team snapshot (`isConfigured`); event mode drops the away side and the
//! colour mapping starts unconfirmed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::match_roster::{self, MatchMode, MatchRoster, TeamSide};
use crate::mission_compat::MissionMatchConfiguration;
use crate::planning::PlannedMission;
use crate::teams::{Team, TeamStore};

/// SwiftUI coalesces rapid edits for 250 ms before touching linked folders.
pub const LINKED_FOLDER_SYNC_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedPolicy {
    Overwrite,
    OnlyIfAbsent,
}

fn decoded(team: Option<Team>) -> Option<Team> {
    team.map(|mut t| {
        t.normalize_loaded();
        t
    })
}

/// SwiftUI `makeMatchRoster(for:)`: `None` until a team snapshot is set.
pub fn make_match_roster(config: &MissionMatchConfiguration, folder: &Path) -> Option<MatchRoster> {
    if !config.is_configured() {
        return None;
    }
    let team_mode = config.mode == MatchMode::Team;
    let mut roster = MatchRoster::new(folder);
    roster.mode = Some(config.mode);
    roster.home_team_id = config.home_team_id.clone();
    roster.home_team_snapshot = decoded(config.team(TeamSide::Home));
    if team_mode {
        roster.away_team_id = config.away_team_id.clone();
        roster.away_team_snapshot = decoded(config.team(TeamSide::Away));
    }
    Some(roster)
}

/// Whether a side has a team id but no snapshot (setups saved by older Rust builds, which
/// stored only ids).
pub fn needs_snapshots(config: &MissionMatchConfiguration) -> bool {
    (config.home_team_id.is_some() && config.home_team_snapshot.is_none())
        || (config.away_team_id.is_some() && config.away_team_snapshot.is_none())
}

/// Fills missing snapshots from the live Teams library. SwiftUI always stores a snapshot with
/// the id, so this only matters for setups older Rust builds wrote.
pub fn with_library_snapshots(config: &MissionMatchConfiguration, store: &TeamStore) -> MissionMatchConfiguration {
    let mut config = config.clone();
    for side in TeamSide::ALL {
        let (id, snapshot) = match side {
            TeamSide::Home => (&config.home_team_id, &config.home_team_snapshot),
            TeamSide::Away => (&config.away_team_id, &config.away_team_snapshot),
        };
        if snapshot.is_none()
            && let Some(team) = id.as_deref().and_then(|id| store.team(id)).cloned()
        {
            config.set_team(side, Some(&team));
        }
    }
    config
}

/// Writes `folder`'s roster from `config` under `policy`. Returns the saved roster, or `None`
/// when nothing was written (no setup, not configured, or a roster exists under
/// [`SeedPolicy::OnlyIfAbsent`]). `load_store` is only called for setups without snapshots.
pub fn seed_folder_with(
    config: Option<&MissionMatchConfiguration>,
    folder: &Path,
    policy: SeedPolicy,
    load_store: impl FnOnce() -> TeamStore,
) -> anyhow::Result<Option<MatchRoster>> {
    let Some(config) = config else {
        return Ok(None);
    };
    if policy == SeedPolicy::OnlyIfAbsent && match_roster::file_path(folder).exists() {
        return Ok(None);
    }
    let resolved;
    let config = if needs_snapshots(config) {
        resolved = with_library_snapshots(config, &load_store());
        &resolved
    } else {
        config
    };
    let Some(roster) = make_match_roster(config, folder) else {
        return Ok(None);
    };
    match_roster::save(folder, &roster).map(Some)
}

/// [`seed_folder_with`] against the Teams library on disk.
pub fn seed_folder(
    config: Option<&MissionMatchConfiguration>,
    folder: &Path,
    policy: SeedPolicy,
) -> anyhow::Result<Option<MatchRoster>> {
    seed_folder_with(config, folder, policy, crate::teams::load_team_store)
}

/// [`seed_folder`] for paths where SwiftUI ignores roster failures (`try?`): logs them.
/// Returns whether a roster was written.
pub fn seed_folder_logged(config: Option<&MissionMatchConfiguration>, folder: &Path, policy: SeedPolicy) -> bool {
    match seed_folder(config, folder, policy) {
        Ok(saved) => saved.is_some(),
        Err(e) => {
            eprintln!("Could not save match setup for {}: {e:#}", folder.display());
            false
        }
    }
}

// -----------------------------------------------------------------------------
// Debounced linked-folder sync
// -----------------------------------------------------------------------------

struct Pending {
    mission: PlannedMission,
    exclude: Option<PathBuf>,
    due: Instant,
}

#[derive(Default)]
struct SyncState {
    /// Per mission, what its linked folders were last synced from (or loaded with). `None`
    /// until a store was loaded, so a first save never syncs every folder.
    baseline: Option<HashMap<String, String>>,
    pending: HashMap<String, Pending>,
    /// A folder the next sync of a mission skips (it was just written from a folder tab).
    exclusions: HashMap<String, PathBuf>,
    worker_running: bool,
    synced: Vec<PathBuf>,
}

/// SwiftUI `scheduleLinkedFolderSync`: rewrites linked folders' mission context and match
/// roster after edits, coalesced per mission. The app uses [`shared`]; tests make their own.
#[derive(Default)]
pub struct LinkedFolderSync {
    state: Mutex<SyncState>,
    /// Whether due syncs run on a background thread ([`shared`]) or only on [`Self::flush`].
    background: bool,
}

/// The app's linked-folder sync.
pub fn shared() -> &'static LinkedFolderSync {
    static SHARED: OnceLock<LinkedFolderSync> = OnceLock::new();
    SHARED.get_or_init(|| LinkedFolderSync { state: Mutex::default(), background: !cfg!(test) })
}

/// What a mission's linked folders are written from: everything except the links themselves
/// (linking, ingest and relocation write their folder directly and sync nothing, like
/// SwiftUI's `syncLinkedFolders: false`).
fn fingerprint(mission: &PlannedMission) -> String {
    let mut m = mission.clone();
    m.linked_folder_paths.clear();
    serde_json::to_string(&m).unwrap_or_default()
}

/// Removes the entries that are due; returns them and how long until the next one.
fn take_due(st: &mut SyncState, now: Instant) -> (Vec<Pending>, Option<Duration>) {
    let ids: Vec<String> = st.pending.iter().filter(|(_, p)| p.due <= now).map(|(id, _)| id.clone()).collect();
    let due: Vec<Pending> = ids.iter().filter_map(|id| st.pending.remove(id)).collect();
    let wait = st.pending.values().map(|p| p.due.saturating_duration_since(now)).min();
    (due, wait)
}

impl LinkedFolderSync {
    fn lock(&self) -> std::sync::MutexGuard<'_, SyncState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records the missions as loaded (startup or an external reload): later saves sync only
    /// what changed after this.
    pub fn reset_baseline(&self, missions: &[PlannedMission]) {
        self.lock().baseline = Some(missions.iter().map(|m| (m.id.clone(), fingerprint(m))).collect());
    }

    /// The next sync of `mission_id` skips `folder` (SwiftUI `excludingSyncPath`).
    pub fn exclude_from_next_sync(&self, mission_id: &str, folder: &Path) {
        self.lock().exclusions.insert(mission_id.to_string(), folder.to_path_buf());
    }

    /// Called after the store is saved: every mission that changed since the last save and has
    /// linked folders gets its folders' context and roster rewritten after
    /// [`LINKED_FOLDER_SYNC_DELAY`] of quiet. Deleted missions drop their pending sync.
    pub fn note_saved(&'static self, missions: &[PlannedMission]) {
        if self.schedule(missions) {
            std::thread::spawn(move || self.run_worker());
        }
    }

    /// Schedules changed missions; true when a background worker should start.
    fn schedule(&self, missions: &[PlannedMission]) -> bool {
        let mut st = self.lock();
        let current: HashMap<String, String> = missions.iter().map(|m| (m.id.clone(), fingerprint(m))).collect();
        if let Some(baseline) = st.baseline.take() {
            let due = Instant::now() + LINKED_FOLDER_SYNC_DELAY;
            for m in missions {
                if m.linked_folder_paths.is_empty() || baseline.get(&m.id) == current.get(&m.id) {
                    continue;
                }
                let exclude = st.exclusions.remove(&m.id);
                let exclude = exclude.or_else(|| st.pending.get(&m.id).and_then(|p| p.exclude.clone()));
                st.pending.insert(m.id.clone(), Pending { mission: m.clone(), exclude, due });
            }
        }
        st.pending.retain(|id, _| current.contains_key(id));
        st.baseline = Some(current);
        let start = self.background && !st.pending.is_empty() && !st.worker_running;
        if start {
            st.worker_running = true;
        }
        start
    }

    fn run_worker(&self) {
        loop {
            let (due, wait) = {
                let mut st = self.lock();
                if st.pending.is_empty() {
                    st.worker_running = false;
                    return;
                }
                take_due(&mut st, Instant::now())
            };
            for p in due {
                self.run_sync(&p);
            }
            if let Some(wait) = wait {
                std::thread::sleep(wait);
            }
        }
    }

    fn run_sync(&self, p: &Pending) {
        let synced =
            crate::planning::MissionPlanStore::sync_linked_folders_with_roster(&p.mission, p.exclude.as_deref());
        self.lock().synced.extend(synced);
    }

    /// Folders a sync rewrote since the last call, so an open folder can reload its mission
    /// context and match setup.
    pub fn take_synced_folders(&self) -> Vec<PathBuf> {
        std::mem::take(&mut self.lock().synced)
    }

    /// Runs every pending sync now (tests, and at quit so a mission edit made just before
    /// quitting still reaches its linked folders).
    pub fn flush(&self) {
        let due = take_due(&mut self.lock(), Instant::now() + Duration::from_secs(3600)).0;
        for p in due {
            self.run_sync(&p);
        }
    }

    #[cfg(test)]
    fn has_pending(&self, mission_id: &str) -> bool {
        self.lock().pending.contains_key(mission_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::Team;

    fn team(id: &str, name: &str) -> Team {
        Team { id: id.into(), name: name.into(), ..Default::default() }
    }

    const HOME: &str = "1A2B3C4D-1111-4B6C-9D0E-000000000101";
    const AWAY: &str = "2B3C4D5E-2222-4B6C-9D0E-000000000202";

    #[test]
    fn rosters_need_a_snapshot_and_event_mode_drops_away() {
        let dir = crate::test_support::TempDir::new("mission_seed_make");
        let mut config = MissionMatchConfiguration::new(MatchMode::Team);
        assert!(make_match_roster(&config, dir.path()).is_none());
        config.set_team(TeamSide::Home, Some(&team(HOME, "Home FC")));
        config.set_team(TeamSide::Away, Some(&team(AWAY, "Away FC")));
        let roster = make_match_roster(&config, dir.path()).unwrap();
        assert_eq!(roster.mode, Some(MatchMode::Team));
        assert_eq!(roster.home_team_snapshot.as_ref().unwrap().name, "Home FC");
        assert_eq!(roster.away_team_id.as_deref(), Some(AWAY));
        assert!(!roster.cluster_mapping_confirmed && !roster.cluster_flipped);

        config.mode = MatchMode::Event;
        let event = make_match_roster(&config, dir.path()).unwrap();
        assert!(event.away_team_id.is_none() && event.away_team_snapshot.is_none());
        assert_eq!(event.home_team_id.as_deref(), Some(HOME));
    }

    #[test]
    fn seeding_follows_the_policy_and_fills_old_id_only_setups() {
        let dir = crate::test_support::TempDir::new("mission_seed_policy");
        let folder = dir.path();
        let library = || TeamStore { teams: vec![team(HOME, "Library Home")], ..Default::default() };
        // An id without a snapshot (older Rust builds) resolves through the library.
        let config = MissionMatchConfiguration { home_team_id: Some(HOME.into()), ..Default::default() };
        let saved = seed_folder_with(Some(&config), folder, SeedPolicy::OnlyIfAbsent, library).unwrap().unwrap();
        assert_eq!(saved.home_team_snapshot.unwrap().name, "Library Home");

        let mut other = MissionMatchConfiguration::new(MatchMode::Team);
        other.set_team(TeamSide::Home, Some(&team(AWAY, "Snapshot Team")));
        let never = || -> TeamStore { panic!("snapshots don't need the library") };
        assert!(seed_folder_with(Some(&other), folder, SeedPolicy::OnlyIfAbsent, never).unwrap().is_none());
        assert_eq!(match_roster::load(folder).unwrap().home_team_snapshot.unwrap().name, "Library Home");
        seed_folder_with(Some(&other), folder, SeedPolicy::Overwrite, never).unwrap().unwrap();
        assert_eq!(match_roster::load(folder).unwrap().home_team_snapshot.unwrap().name, "Snapshot Team");
        // No setup or an unconfigured one writes nothing.
        assert!(seed_folder_with(None, folder, SeedPolicy::Overwrite, never).unwrap().is_none());
        let empty = MissionMatchConfiguration::new(MatchMode::Event);
        assert!(seed_folder_with(Some(&empty), folder, SeedPolicy::Overwrite, never).unwrap().is_none());
    }

    #[test]
    fn linking_and_relocating_overwrite_the_folder_roster() {
        let dir = crate::test_support::TempDir::new("mission_seed_link");
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let mut config = MissionMatchConfiguration::new(MatchMode::Team);
        config.set_team(TeamSide::Home, Some(&team(HOME, "Home FC")));
        let mission = PlannedMission { match_configuration: Some(config), ..Default::default() };
        let id = mission.id.clone();
        let mut store = crate::planning::MissionPlanStore { missions: vec![mission], quick_presets: Vec::new() };
        match_roster::save(&a, &MatchRoster::new(&a)).unwrap();
        store.link_folder(&id, &a).unwrap();
        assert_eq!(match_roster::load(&a).unwrap().home_team_snapshot.unwrap().name, "Home FC");
        let linked = store.mission(&id).unwrap().linked_folder_paths[0].clone();
        store.relocate_linked_folder(&id, &linked, &b).unwrap();
        assert_eq!(match_roster::load(&b).unwrap().home_team_id.as_deref(), Some(HOME));
    }

    #[test]
    fn saves_sync_changed_missions_to_their_linked_folders() {
        let sync: &'static LinkedFolderSync = Box::leak(Box::default());
        let dir = crate::test_support::TempDir::new("mission_seed_sync");
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let mut mission = PlannedMission { title: "Cup".into(), ..Default::default() };
        mission.linked_folder_paths = vec![a.to_string_lossy().into(), b.to_string_lossy().into()];
        let mut missions = vec![mission.clone()];
        sync.note_saved(&missions);
        assert!(!sync.has_pending(&mission.id), "no baseline yet: the first save syncs nothing");
        sync.reset_baseline(&missions);
        sync.note_saved(&missions);
        assert!(!sync.has_pending(&mission.id), "an unchanged mission syncs nothing");

        let mut config = MissionMatchConfiguration::new(MatchMode::Team);
        config.set_team(TeamSide::Home, Some(&team(HOME, "Home FC")));
        missions[0].match_configuration = Some(config);
        sync.exclude_from_next_sync(&mission.id, &b);
        sync.note_saved(&missions);
        sync.flush();
        assert_eq!(match_roster::load(&a).unwrap().home_team_snapshot.unwrap().name, "Home FC");
        assert!(crate::planning::folder_mission_context_path(&a).exists());
        assert!(!match_roster::file_path(&b).exists(), "the excluded folder is skipped");
        assert!(sync.take_synced_folders().iter().any(|f| f.ends_with("a")));

        // Linking or unlinking alone is not an edit.
        missions[0].linked_folder_paths.pop();
        sync.note_saved(&missions);
        assert!(!sync.has_pending(&mission.id));
    }
}
