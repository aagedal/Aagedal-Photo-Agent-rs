//! The background jersey pass ("Scan Jerseys Only" / "Add Jersey Numbers"), a port of SwiftUI's
//! `addJerseyNumbers` → `runJerseyPass` (FRVM:2933-3153).
//!
//! Two layers, both free of GPUI:
//! - [`start_scan`] runs OCR on worker threads (`max(4, min(8, cores))`, like SwiftUI) and
//!   streams [`ScanEvent`]s; cancelling keeps what was read.
//! - [`JerseyPass`] owns the live [`ReviewSession`] the user keeps editing while the scan runs,
//!   merges readings strictly additively (faces, groups, names and decisions stay), publishes them
//!   on SwiftUI's live-resolve cadence, decides when to save (user edits after 5 s, numbers alone
//!   after 15 s), and reports SwiftUI's completion messages.
//!
//! Also here: the jersey-button restore rule (`restoreJerseyScanChoice`) and
//! `canAddJerseyNumbers`.

// ConfiguredScan and the scan controls are for the face manager's scan menu (S8 UI hooks).
#![allow(dead_code)]

use crate::jersey_data::{FolderJerseyData, JerseyFace, SPORTS_LENS, SaveOutcome};
use crate::jersey_detect::{self, JerseyReading};
use crate::jersey_ocr::TextRecognizer;
use crate::jersey_review::ReviewSession;
use crate::match_roster::MatchRoster;
use image::RgbaImage;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Save soon after a user decision during a scan.
pub const USER_EDIT_SAVE_INTERVAL: Duration = Duration::from_secs(5);
/// Numbers alone can wait a little longer.
pub const NUMBERS_SAVE_INTERVAL: Duration = Duration::from_secs(15);
/// Live resolution runs at most this often (or 20× its own duration, whichever is longer).
pub const MIN_LIVE_RESOLVE_INTERVAL: Duration = Duration::from_secs(2);
/// The final save is retried while the user keeps editing.
pub const FINAL_SAVE_ATTEMPTS: usize = 6;

/// Scan settings, from SwiftUI's sports defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScanConfig {
    pub ocr_confidence_threshold: f32,
    pub min_height_fraction: f64,
    pub working_dimension: u32,
    pub concurrency: usize,
}

impl ScanConfig {
    pub fn from_settings() -> Self {
        Self {
            ocr_confidence_threshold: crate::jersey_data::settings::ocr_confidence_threshold(),
            min_height_fraction: crate::jersey_data::settings::number_min_height_fraction(),
            working_dimension: jersey_detect::HIGH_DETAIL_WORKING_DIMENSION,
            concurrency: default_concurrency(),
        }
    }
}

/// `max(4, min(8, cores))`.
pub fn default_concurrency() -> usize {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    cores.clamp(4, 8)
}

/// One photo to read, with the faces already known in it.
#[derive(Debug, Clone)]
pub struct ScanPhoto {
    pub path: PathBuf,
    /// NFC file name, the key numbers are stored under.
    pub file_name: String,
    pub faces: Vec<JerseyFace>,
}

/// Decodes an EXIF-oriented working image with the given long side.
pub type Decoder = Arc<dyn Fn(&Path, u32) -> anyhow::Result<RgbaImage> + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub enum ScanEvent {
    /// One photo read (possibly with no numbers).
    Read { file_name: String, readings: Vec<JerseyReading> },
    /// One photo could not be decoded or recognised.
    Failed { file_name: String, error: String },
    /// Every worker stopped (finished or cancelled).
    Finished,
}

/// A running scan. Dropping it does not stop the workers; call [`ScanHandle::cancel`].
pub struct ScanHandle {
    cancel: Arc<AtomicBool>,
    pub events: Receiver<ScanEvent>,
    pub total: usize,
}

impl ScanHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }
}

/// Start reading jersey numbers on `config.concurrency` worker threads.
pub fn start_scan(
    photos: Vec<ScanPhoto>,
    recognizer: Arc<dyn TextRecognizer>,
    decode: Decoder,
    config: ScanConfig,
) -> ScanHandle {
    let total = photos.len();
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = channel();
    let queue = Arc::new(Mutex::new(photos.into_iter().collect::<VecDeque<_>>()));
    let workers = config.concurrency.max(1).min(total.max(1));
    let remaining = Arc::new(std::sync::atomic::AtomicUsize::new(workers));
    for _ in 0..workers {
        let queue = Arc::clone(&queue);
        let cancel = Arc::clone(&cancel);
        let tx: Sender<ScanEvent> = tx.clone();
        let recognizer = Arc::clone(&recognizer);
        let decode = Arc::clone(&decode);
        let remaining = Arc::clone(&remaining);
        std::thread::Builder::new()
            .name("jersey-ocr".into())
            .spawn(move || {
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let Some(photo) = queue.lock().ok().and_then(|mut q| q.pop_front()) else { break };
                    let event = match read_photo(&photo, recognizer.as_ref(), &decode, &config, &cancel) {
                        Ok(readings) => ScanEvent::Read { file_name: photo.file_name, readings },
                        Err(error) => ScanEvent::Failed { file_name: photo.file_name, error },
                    };
                    // A cancelled photo is not counted as read or failed (SwiftUI drops it).
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if tx.send(event).is_err() {
                        break;
                    }
                }
                if remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                    let _ = tx.send(ScanEvent::Finished);
                }
            })
            .expect("spawn jersey OCR worker");
    }
    if workers == 0 {
        let _ = tx.send(ScanEvent::Finished);
    }
    ScanHandle { cancel, events: rx, total }
}

/// Read one photo: decode the high-detail working image, detect, associate with its faces.
pub fn read_photo(
    photo: &ScanPhoto,
    recognizer: &dyn TextRecognizer,
    decode: &Decoder,
    config: &ScanConfig,
    cancel: &AtomicBool,
) -> Result<Vec<JerseyReading>, String> {
    let image = decode(&photo.path, config.working_dimension).map_err(|e| e.to_string())?;
    let raws = jersey_detect::detect_numbers(
        recognizer,
        &image,
        config.ocr_confidence_threshold,
        config.min_height_fraction,
        Some(cancel),
    )
    .map_err(|e| e.to_string())?;
    let faces: Vec<&JerseyFace> = photo.faces.iter().collect();
    Ok(jersey_detect::associate(&raws, &faces))
}

/// The photos of a folder paired with their known faces.
pub fn scan_photos(data: &FolderJerseyData, photos: &[(PathBuf, String)]) -> Vec<ScanPhoto> {
    photos
        .iter()
        .map(|(path, name)| {
            let key = crate::swift_url::normalize(name, crate::swift_url::Form::Nfc);
            ScanPhoto {
                path: path.clone(),
                faces: data.faces.iter().filter(|f| f.file_name == key).cloned().collect(),
                file_name: key,
            }
        })
        .collect()
}

// -----------------------------------------------------------------------------
// Pass driver
// -----------------------------------------------------------------------------

/// How a jersey pass ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanOutcome {
    Completed,
    Partial,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanCompletion {
    pub outcome: ScanOutcome,
    pub processed: usize,
    pub failures: usize,
    pub persistence_error: Option<String>,
}

impl ScanCompletion {
    /// SwiftUI's error banner text, if any (FRVM:3120-3124).
    pub fn error_message(&self) -> Option<String> {
        if let Some(e) = &self.persistence_error {
            return Some(tr!("Failed to save jersey numbers: %@", e));
        }
        (self.failures > 0).then(|| {
            if self.failures == 1 {
                tr!("1 photo couldn’t be read for jersey numbers.").to_string()
            } else {
                tr!("%lld photos couldn’t be read for jersey numbers.", self.failures)
            }
        })
    }
}

/// "Jersey numbers were not scanned. …" (the folder data could not be read).
pub fn not_scanned_message(reason: &str) -> String {
    tr!("Jersey numbers were not scanned. %@", reason)
}

/// In-progress text for the face bar (EFMV:241-242).
pub fn progress_text(processed: usize, total: usize) -> String {
    tr!(
        "Scanning jersey numbers (%@) — you can review numbers and name groups while it runs.",
        format!("{processed}/{total}")
    )
}

/// The live state of a jersey pass over one folder.
pub struct JerseyPass {
    pub session: ReviewSession,
    pending: BTreeMap<String, Vec<JerseyReading>>,
    pub processed: usize,
    pub failures: usize,
    pub total: usize,
    next_live_update: Instant,
    last_save: Instant,
    has_unsaved_numbers: bool,
    last_save_failed: bool,
    pub persistence_error: Option<String>,
    pub finished: bool,
}

impl JerseyPass {
    /// Begin a pass on a folder's data (loaded from disk). Sets the Sports lens and starts the
    /// arrival waves; the session keeps every face, group, name and earlier decision.
    pub fn begin(mut data: FolderJerseyData, roster: Option<MatchRoster>, total: usize, now: Instant) -> Self {
        data.active_lens = Some(SPORTS_LENS.to_string());
        let mut session = ReviewSession::new(data, roster);
        session.start_live_numbers();
        Self {
            session,
            pending: BTreeMap::new(),
            processed: 0,
            failures: 0,
            total,
            next_live_update: now,
            last_save: now,
            has_unsaved_numbers: false,
            last_save_failed: false,
            persistence_error: None,
            finished: false,
        }
    }

    /// Feed one worker event. Returns true when the live queue changed.
    pub fn handle_event(&mut self, event: ScanEvent, cancelled: bool, now: Instant) -> bool {
        match event {
            ScanEvent::Read { file_name, readings } => {
                self.processed += 1;
                if !readings.is_empty() {
                    self.pending.insert(file_name, readings);
                }
            }
            ScanEvent::Failed { .. } => {
                if !cancelled {
                    self.failures += 1;
                    self.processed += 1;
                }
            }
            ScanEvent::Finished => {
                self.finished = true;
                return false;
            }
        }
        if cancelled || now < self.next_live_update {
            return false;
        }
        self.publish_readings(now)
    }

    /// Merge the readings since the last call into the live data and the review queue, then
    /// resolve them so they can be reviewed while the scan continues.
    pub fn publish_readings(&mut self, now: Instant) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        let found = std::mem::take(&mut self.pending);
        let added = jersey_detect::merge_readings(&found, &mut self.session.data);
        if added > 0 {
            self.has_unsaved_numbers = true;
            self.session.has_unsaved_changes = true;
        }
        self.session.note_numbers_arrived(found.keys().map(String::as_str));
        let started = Instant::now();
        self.session.resolve(true);
        self.session.advance_arrival_wave();
        self.next_live_update = now + MIN_LIVE_RESOLVE_INTERVAL.max(started.elapsed() * 20);
        true
    }

    /// Whether to save now: user decisions after 5 s, numbers alone after 15 s; after a failed
    /// save only the final save retries.
    pub fn should_save(&self, now: Instant) -> bool {
        if self.last_save_failed {
            return false;
        }
        let since = now.saturating_duration_since(self.last_save);
        (self.session.has_unsaved_user_edits && since >= USER_EDIT_SAVE_INTERVAL)
            || (self.has_unsaved_numbers && since >= NUMBERS_SAVE_INTERVAL)
    }

    /// Record the result of a save attempt.
    pub fn note_save(&mut self, result: &anyhow::Result<SaveOutcome>, now: Instant) {
        self.last_save = now;
        match result {
            Ok(_) => {
                self.has_unsaved_numbers = false;
                self.last_save_failed = false;
                self.persistence_error = None;
            }
            Err(e) => {
                self.last_save_failed = true;
                self.persistence_error = Some(e.to_string());
            }
        }
    }

    /// Save the live session with `saver`, which writes it where the folder's faces live (the
    /// displayed folder's face database, or a reserved read-modify-write of another folder's).
    pub fn save(
        &mut self,
        now: Instant,
        saver: impl FnOnce(&mut ReviewSession) -> anyhow::Result<SaveOutcome>,
    ) -> anyhow::Result<SaveOutcome> {
        let result = saver(&mut self.session);
        self.note_save(&result, now);
        result
    }

    /// Finish: publish the rest, save with retries while edits keep arriving, and report.
    pub fn finish(
        &mut self,
        cancelled: bool,
        now: Instant,
        mut saver: impl FnMut(&mut ReviewSession) -> anyhow::Result<SaveOutcome>,
    ) -> ScanCompletion {
        self.publish_readings(now);
        for _ in 0..FINAL_SAVE_ATTEMPTS {
            self.last_save_failed = false;
            let result = self.save(now, &mut saver);
            if result.is_err() || !self.session.has_unsaved_user_edits {
                break;
            }
        }
        // Resolve once more after the scan; this run keeps ⌘Z valid (not a user edit).
        self.session.resolve(true);
        ScanCompletion {
            outcome: if cancelled {
                ScanOutcome::Cancelled
            } else if self.failures == 0 {
                ScanOutcome::Completed
            } else {
                ScanOutcome::Partial
            },
            processed: self.processed,
            failures: self.failures,
            persistence_error: self.persistence_error.clone(),
        }
    }
}

// -----------------------------------------------------------------------------
// Scan controls
// -----------------------------------------------------------------------------

/// Whether a folder's saved face data comes from a scan that looked for jersey numbers: it has
/// numbers, or a jersey scan left it in the Sports lens.
pub fn was_scanned_for_jerseys(data: &FolderJerseyData) -> bool {
    data.has_jersey_data() || data.active_lens.as_deref() == Some(SPORTS_LENS)
}

/// True when the folder's faces are already scanned, so numbers can be added to them
/// ("Scan Jerseys Only" is enabled).
pub fn can_add_jersey_numbers(data: &FolderJerseyData) -> bool {
    !(data.faces.is_empty() && data.scanned_photo_count == 0)
}

/// The jersey toggle: opening a folder scanned for jerseys turns it on (also after a relaunch);
/// it never turns it off, and reloading the same folder respects the user's choice.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JerseyScanChoice {
    pub enabled: bool,
    restored_for: Option<PathBuf>,
}

impl JerseyScanChoice {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, restored_for: None }
    }

    pub fn folder_loaded(&mut self, data: &FolderJerseyData) {
        if self.restored_for.as_deref() == Some(data.folder.as_path()) {
            return;
        }
        self.restored_for = Some(data.folder.clone());
        if !self.enabled && was_scanned_for_jerseys(data) {
            self.enabled = true;
        }
    }
}

/// The toolbar's scan button with both toggles (FaceBarView `triggerConfiguredScan`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfiguredScan {
    /// Jerseys on, faces off, folder already scanned.
    AddJerseyNumbers,
    /// Jerseys on otherwise: scan right away, no confirmation (`startFaceAndJerseyScan`, SwiftUI
    /// 23839ccd). With faces already scanned it keeps groups and names and adds the numbers;
    /// Option-click forces the full rescan.
    StartFaceAndJerseyScan,
    FacesOnly,
}

pub fn configured_scan(jerseys: bool, faces: bool, folder_scanned: bool) -> ConfiguredScan {
    match (jerseys, faces) {
        (true, false) if folder_scanned => ConfiguredScan::AddJerseyNumbers,
        (true, _) => ConfiguredScan::StartFaceAndJerseyScan,
        _ => ConfiguredScan::FacesOnly,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jersey_data::{FaceJersey, NumberClaimState, VisionRect};
    use crate::jersey_ocr::{OcrError, TextObservation};

    /// OCR stub: reads a number from the image's red channel at (0,0), on the full frame only.
    struct PixelOcr;
    impl TextRecognizer for PixelOcr {
        fn engine_name(&self) -> &'static str {
            "pixel"
        }
        fn recognize(&self, image: &RgbaImage) -> Result<Vec<TextObservation>, OcrError> {
            if image.width() != 400 {
                return Ok(vec![]);
            }
            let value = image.get_pixel(0, 0)[0];
            if value == 255 {
                return Err(OcrError::Failed("unreadable".into()));
            }
            Ok(vec![TextObservation {
                text: value.to_string(),
                confidence: 1.0,
                bounding_box: VisionRect::new(0.42, 0.4, 0.04, 0.05),
            }])
        }
    }

    fn decoder() -> Decoder {
        Arc::new(|path: &Path, _max: u32| {
            let stem = path.file_stem().unwrap().to_string_lossy().to_string();
            let value: u8 = stem.trim_start_matches('p').parse().unwrap_or(255);
            Ok(RgbaImage::from_pixel(400, 300, image::Rgba([value, 30, 30, 255])))
        })
    }

    fn photos(names: &[&str], data: &FolderJerseyData) -> Vec<ScanPhoto> {
        let list: Vec<(PathBuf, String)> =
            names.iter().map(|n| (data.folder.join(n), n.to_string())).collect();
        scan_photos(data, &list)
    }

    fn config() -> ScanConfig {
        ScanConfig { ocr_confidence_threshold: 0.5, min_height_fraction: 0.02, working_dimension: 400, concurrency: 4 }
    }

    fn drain(handle: &ScanHandle, pass: &mut JerseyPass) {
        while let Ok(event) = handle.events.recv_timeout(Duration::from_secs(20)) {
            let finished = event == ScanEvent::Finished;
            pass.handle_event(event, handle.is_cancelled(), Instant::now());
            if finished {
                break;
            }
        }
    }

    #[test]
    fn pass_keeps_groups_names_and_decisions_and_reports_failures() {
        let folder = std::env::temp_dir().join(format!("apa_jersey_pass_{}", std::process::id()));
        let mut data = FolderJerseyData::empty(&folder);
        data.faces.push(JerseyFace {
            id: "FACE".into(),
            file_name: "p7.jpg".into(),
            face_rect: VisionRect::new(0.39, 0.5, 0.1, 0.1),
            group_id: Some("G".into()),
            jersey: FaceJersey::default(),
            decisions: Default::default(),
        });
        data.groups.push(crate::jersey_data::JerseyGroup {
            id: "G".into(),
            name: Some("Nora".into()),
            face_ids: vec!["FACE".into()],
            ..Default::default()
        });
        let mut rejected = crate::jersey_data::NumberDetection::new(
            data.image_url_for("p9.jpg"),
            9,
            0.5,
            VisionRect::new(0.42, 0.4, 0.04, 0.05),
        );
        rejected.claim_state = Some(NumberClaimState::Rejected);
        data.number_detections.push(rejected.clone());

        let scan = photos(&["p7.jpg", "p9.jpg", "p12.jpg", "bad.jpg"], &data);
        assert_eq!(scan[0].faces.len(), 1);
        let handle = start_scan(scan, Arc::new(PixelOcr), decoder(), config());
        let mut pass = JerseyPass::begin(data, None, handle.total, Instant::now());
        drain(&handle, &mut pass);
        let completion = pass.finish(false, Instant::now(), in_memory);

        assert_eq!(completion.outcome, ScanOutcome::Partial);
        assert_eq!((completion.processed, completion.failures), (4, 1));
        assert_eq!(completion.error_message().as_deref(), Some("1 photo couldn\u{2019}t be read for jersey numbers."));
        let data = &pass.session.data;
        assert_eq!(data.active_lens.as_deref(), Some("sports"));
        assert_eq!(data.groups[0].name.as_deref(), Some("Nora"));
        assert_eq!(data.faces[0].jersey.jersey_number, Some(7), "the number under the face goes onto it");
        let rejected_after = data.detection(&rejected.id).unwrap();
        assert_eq!(rejected_after.effective_claim_state(), NumberClaimState::Rejected, "decisions stay");
        let standalone: Vec<u32> = data.number_detections.iter().map(|d| d.number).collect();
        assert_eq!(standalone, [9, 12], "the re-read #9 overlaps the rejected one and is not added again");
    }

    #[test]
    fn cancelling_stops_and_keeps_what_was_read() {
        let data = FolderJerseyData::empty(Path::new("/tmp/apa-cancel"));
        let names: Vec<String> = (10..60).map(|n| format!("p{n}.jpg")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut cfg = config();
        cfg.concurrency = 1;
        let handle = start_scan(photos(&refs, &data), Arc::new(PixelOcr), decoder(), cfg);
        let mut pass = JerseyPass::begin(data, None, handle.total, Instant::now());
        let first = handle.events.recv_timeout(Duration::from_secs(20)).unwrap();
        pass.handle_event(first, false, Instant::now());
        handle.cancel();
        drain(&handle, &mut pass);
        let completion = pass.finish(true, Instant::now(), in_memory);
        assert_eq!(completion.outcome, ScanOutcome::Cancelled);
        assert!(completion.processed < 50);
        assert!(!pass.session.data.number_detections.is_empty(), "a cancelled pass keeps its numbers");
    }

    #[test]
    fn save_cadence_follows_swiftui() {
        let t0 = Instant::now();
        let mut pass = JerseyPass::begin(FolderJerseyData::empty(Path::new("/tmp")), None, 0, t0);
        assert!(!pass.should_save(t0 + Duration::from_secs(60)));
        pass.has_unsaved_numbers = true;
        assert!(!pass.should_save(t0 + Duration::from_secs(14)));
        assert!(pass.should_save(t0 + Duration::from_secs(15)));
        pass.has_unsaved_numbers = false;
        pass.session.has_unsaved_user_edits = true;
        assert!(!pass.should_save(t0 + Duration::from_secs(4)));
        assert!(pass.should_save(t0 + Duration::from_secs(5)));
        pass.note_save(&Err(anyhow::anyhow!("disk full")), t0);
        assert!(!pass.should_save(t0 + Duration::from_secs(60)), "only the final save retries");
        assert_eq!(
            ScanCompletion { outcome: ScanOutcome::Completed, processed: 1, failures: 3, persistence_error: Some("disk full".into()) }
                .error_message()
                .as_deref(),
            Some("Failed to save jersey numbers: disk full")
        );
        assert_eq!(
            ScanCompletion { outcome: ScanOutcome::Partial, processed: 3, failures: 2, persistence_error: None }
                .error_message()
                .as_deref(),
            Some("2 photos couldn\u{2019}t be read for jersey numbers.")
        );
    }

    fn folder_with(numbers: bool, lens: Option<&str>, folder: &str) -> FolderJerseyData {
        let mut data = FolderJerseyData::empty(Path::new(folder));
        data.faces.push(JerseyFace {
            id: "F".into(),
            file_name: "photo.jpg".into(),
            face_rect: VisionRect::new(0.2, 0.2, 0.3, 0.3),
            group_id: None,
            jersey: FaceJersey::default(),
            decisions: Default::default(),
        });
        data.scanned_photo_count = 1;
        if numbers {
            data.number_detections.push(crate::jersey_data::NumberDetection::new(
                data.image_url_for("photo.jpg"),
                7,
                1.0,
                VisionRect::default(),
            ));
        }
        data.active_lens = lens.map(str::to_string);
        data
    }

    // JerseyScanChoiceTests
    #[test]
    fn jersey_scan_choice_per_folder() {
        let mut choice = JerseyScanChoice::new(false);
        choice.folder_loaded(&folder_with(true, None, "/a"));
        assert!(choice.enabled, "opening a folder scanned for jersey numbers turns the button on");

        let mut off = JerseyScanChoice::new(false);
        off.folder_loaded(&folder_with(false, None, "/b"));
        assert!(!off.enabled);
        let mut on = JerseyScanChoice::new(true);
        on.folder_loaded(&folder_with(false, None, "/b"));
        assert!(on.enabled, "a face-only folder leaves the button as it was");

        let mut lens = JerseyScanChoice::new(false);
        lens.folder_loaded(&folder_with(false, Some("sports"), "/c"));
        assert!(lens.enabled, "the Sports lens a jersey scan left counts");

        let mut reload = JerseyScanChoice::new(false);
        let data = folder_with(true, None, "/d");
        reload.folder_loaded(&data);
        assert!(reload.enabled);
        reload.enabled = false;
        reload.folder_loaded(&data);
        assert!(!reload.enabled, "reloading the open folder keeps the button off");
    }

    #[test]
    fn scan_controls() {
        assert!(can_add_jersey_numbers(&folder_with(false, None, "/a")));
        assert!(!can_add_jersey_numbers(&FolderJerseyData::empty(Path::new("/a"))));
        assert_eq!(configured_scan(true, false, true), ConfiguredScan::AddJerseyNumbers);
        assert_eq!(configured_scan(true, false, false), ConfiguredScan::StartFaceAndJerseyScan);
        assert_eq!(configured_scan(true, true, true), ConfiguredScan::StartFaceAndJerseyScan);
        assert_eq!(configured_scan(false, true, true), ConfiguredScan::FacesOnly);
        assert!((4..=8).contains(&default_concurrency()));
        assert_eq!(
            progress_text(3, 10),
            "Scanning jersey numbers (3/10) \u{2014} you can review numbers and name groups while it runs."
        );
    }

    /// Keeps the numbers in memory, like a folder without face data.
    fn in_memory(_: &mut ReviewSession) -> anyhow::Result<SaveOutcome> {
        Ok(SaveOutcome::NoFaceData)
    }

    #[test]
    fn pass_persists_into_face_data_through_the_face_database() {
        use crate::faces::{FaceDataLoad, FaceDatabase};
        let folder = std::env::temp_dir().join(format!("apa_jersey_pass_save_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join(".face_data")).unwrap();
        let file = crate::face_data_store::data_file_path(&folder);
        std::fs::write(
            &file,
            r#"{"activeLens":"face","faces":[],"folderURL":"","groups":[],"lastScanDate":1,"scanComplete":true,"scannedFiles":{"/x/p12.jpg":{}},"custom":1}"#,
        )
        .unwrap();
        let FaceDataLoad::Loaded(mut db) = FaceDatabase::load_detailed(&folder) else { panic!("loads") };
        let data = crate::jersey_data::from_face_database(&folder, &db);
        assert!(can_add_jersey_numbers(&data));
        let handle = start_scan(photos(&["p12.jpg"], &data), Arc::new(PixelOcr), decoder(), config());
        let mut pass = JerseyPass::begin(data, None, handle.total, Instant::now());
        drain(&handle, &mut pass);
        // The displayed folder: apply to its face database and save that.
        let completion = pass.finish(false, Instant::now(), |session| {
            if crate::jersey_review::apply_session_to_face_database(session, &mut db) {
                db.save(&folder)?;
            }
            crate::jersey_review::note_session_saved(session);
            Ok(SaveOutcome::Saved)
        });
        assert_eq!(completion.error_message(), None);
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved["activeLens"], "sports");
        assert_eq!(saved["numberDetections"][0]["number"], 12);
        assert_eq!(saved["custom"], 1, "unknown keys are kept");

        // Another folder's session: a reserved read-modify-write through the face database.
        let mut session = pass.session;
        session.data.number_detections[0].number = 13;
        session.has_unsaved_changes = true;
        let reread = crate::jersey_review::save_session_to_folder(&mut session).unwrap().unwrap();
        assert!(!session.has_unsaved_changes);
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved["numberDetections"][0]["number"], 13);
        assert_eq!(crate::jersey_data::from_face_database(&folder, &reread).number_detections[0].number, 13);
        // The displayed database is now stale and refuses to overwrite the newer file.
        db.note_data_change();
        let err = db.save(&folder).unwrap_err();
        assert!(crate::face_data_store::is_changed_on_disk(&err));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
