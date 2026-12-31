//! Queue + floating progress banner state for on-demand AI mask model downloads (SwiftUI PR #167
//! `AIMaskModelManager.DownloadOverlayBanner`).
//!
//! Downloads run one at a time on a background worker owned by the app; this module only tracks
//! which models were requested together, their live progress, and what the hovering Develop
//! canvas banner should say (downloading → ready / failed). It is pure state so the banner logic
//! is unit-testable without GPUI.

use crate::l10n::tr;
use crate::ai_masking::AiMaskModelKind;
use std::collections::{HashMap, VecDeque};

/// Delay before a "Model Ready" banner dismisses itself.
pub const AI_MASK_READY_BANNER_SECONDS: u64 = 5;

#[derive(Debug, Clone, PartialEq)]
pub enum AiMaskModelInstallState {
    Queued,
    Downloading { fraction: f32, verifying: bool },
    Installed,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AiMaskDownloadBannerKind {
    Downloading {
        kinds: Vec<AiMaskModelKind>,
        fraction: f32,
        preparing: bool,
    },
    Ready {
        kinds: Vec<AiMaskModelKind>,
    },
    Failed {
        kinds: Vec<AiMaskModelKind>,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct AiMaskDownloadBanner {
    pub kind: AiMaskDownloadBannerKind,
}

fn single(kinds: &[AiMaskModelKind]) -> Option<AiMaskModelKind> {
    (kinds.len() == 1).then(|| kinds[0])
}

impl AiMaskDownloadBanner {
    pub fn title(&self) -> String {
        match &self.kind {
            AiMaskDownloadBannerKind::Downloading { kinds, .. } => match single(kinds) {
                Some(k) => tr!("Downloading %@ Model…", tr(k.spec().title)),
                None => tr!("Downloading Masking Models…").to_string(),
            },
            AiMaskDownloadBannerKind::Ready { kinds } => match single(kinds) {
                Some(k) => tr!("%@ Model Ready", tr(k.spec().title)),
                None => tr!("Masking Models Ready").to_string(),
            },
            AiMaskDownloadBannerKind::Failed { kinds, .. } => match single(kinds) {
                Some(k) => tr!("%@ Model Download Failed", tr(k.spec().title)),
                None => tr!("Masking Model Download Failed").to_string(),
            },
        }
    }

    pub fn subtitle(&self) -> String {
        match &self.kind {
            AiMaskDownloadBannerKind::Downloading {
                kinds, preparing, ..
            } => {
                if *preparing {
                    return if kinds.len() == 1 {
                        tr!("Verifying and installing model…").to_string()
                    } else {
                        tr!("Verifying and installing models…").to_string()
                    };
                }
                match single(kinds) {
                    Some(k) => format!("{} · ~{} MB", k.spec().model_title, k.spec().approx_mb()),
                    None => kinds
                        .iter()
                        .map(|k| k.spec().model_title)
                        .collect::<Vec<_>>()
                        .join(", "),
                }
            }
            AiMaskDownloadBannerKind::Ready { kinds } => match single(kinds) {
                Some(k) => tr!("%@ is ready. Masking tools can now be used.", k.spec().model_title),
                None => tr!("Downloaded models are ready. Masking tools can now be used.").to_string(),
            },
            AiMaskDownloadBannerKind::Failed { message, .. } => message.clone(),
        }
    }

    pub fn kinds(&self) -> &[AiMaskModelKind] {
        match &self.kind {
            AiMaskDownloadBannerKind::Downloading { kinds, .. }
            | AiMaskDownloadBannerKind::Ready { kinds }
            | AiMaskDownloadBannerKind::Failed { kinds, .. } => kinds,
        }
    }
}

/// What a cancel request changed, so the caller can signal the running worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiMaskCancelOutcome {
    /// The model currently downloading was among the cancelled kinds.
    pub cancel_active: bool,
}

#[derive(Debug, Default)]
pub struct AiMaskDownloadTracker {
    states: HashMap<AiMaskModelKind, AiMaskModelInstallState>,
    queue: VecDeque<AiMaskModelKind>,
    active: Option<AiMaskModelKind>,
    tracked: Vec<AiMaskModelKind>,
    completed: Vec<AiMaskModelKind>,
    failed: Vec<AiMaskModelKind>,
    last_failure: Option<String>,
    banner: Option<AiMaskDownloadBanner>,
    ready_generation: u64,
}

impl AiMaskDownloadTracker {
    pub fn banner(&self) -> Option<&AiMaskDownloadBanner> {
        self.banner.as_ref()
    }

    pub fn active(&self) -> Option<AiMaskModelKind> {
        self.active
    }

    /// `true` while `kind` is queued or downloading.
    pub fn is_pending(&self, kind: AiMaskModelKind) -> bool {
        self.active == Some(kind) || self.queue.contains(&kind)
    }

    pub fn is_idle(&self) -> bool {
        self.active.is_none() && self.queue.is_empty()
    }

    /// Short per-model status ("Queued", "Downloading… 42%", "Verifying…") while `kind` is
    /// pending, for the Settings → Develop → Masking Models rows.
    pub fn pending_label(&self, kind: AiMaskModelKind) -> Option<String> {
        if !self.is_pending(kind) {
            return None;
        }
        Some(match self.states.get(&kind) {
            Some(AiMaskModelInstallState::Downloading {
                verifying: true, ..
            }) => tr!("Verifying…").to_string(),
            Some(AiMaskModelInstallState::Downloading { fraction, .. }) => {
                tr!("Downloading… %lld%%", (fraction * 100.0).round() as i32)
            }
            _ => tr!("Queued").to_string(),
        })
    }

    /// Queue `kind` for download. Returns `false` when it is already queued or downloading.
    pub fn enqueue(&mut self, kind: AiMaskModelKind) -> bool {
        if self.is_pending(kind) {
            return false;
        }
        if self.is_idle() {
            // A fresh batch: forget the previous batch's ready/failed bookkeeping.
            self.tracked.clear();
            self.completed.clear();
            self.failed.clear();
            self.last_failure = None;
        }
        if !self.tracked.contains(&kind) {
            self.tracked.push(kind);
        }
        self.failed.retain(|&k| k != kind);
        self.completed.retain(|&k| k != kind);
        self.queue.push_back(kind);
        self.states.insert(kind, AiMaskModelInstallState::Queued);
        self.refresh();
        true
    }

    /// Pop the next queued model and mark it active.
    pub fn start_next(&mut self) -> Option<AiMaskModelKind> {
        if self.active.is_some() {
            return None;
        }
        let next = self.queue.pop_front()?;
        self.active = Some(next);
        self.states.insert(
            next,
            AiMaskModelInstallState::Downloading {
                fraction: 0.0,
                verifying: false,
            },
        );
        self.refresh();
        Some(next)
    }

    pub fn set_progress(&mut self, kind: AiMaskModelKind, fraction: f32, verifying: bool) {
        if self.active != Some(kind) {
            return;
        }
        self.states.insert(
            kind,
            AiMaskModelInstallState::Downloading {
                fraction: fraction.clamp(0.0, 1.0),
                verifying,
            },
        );
        self.refresh();
    }

    /// Record the outcome of the active download. Returns the ready-banner generation when the
    /// batch finished cleanly and a "Ready" banner should auto-dismiss after a delay.
    pub fn finish(&mut self, kind: AiMaskModelKind, result: Result<(), String>) -> Option<u64> {
        if self.active == Some(kind) {
            self.active = None;
        }
        match result {
            Ok(()) => {
                self.states.insert(kind, AiMaskModelInstallState::Installed);
                if !self.completed.contains(&kind) {
                    self.completed.push(kind);
                }
            }
            Err(message) => {
                self.states
                    .insert(kind, AiMaskModelInstallState::Failed(message.clone()));
                if !self.failed.contains(&kind) {
                    self.failed.push(kind);
                }
                self.last_failure = Some(message);
            }
        }
        self.refresh()
    }

    /// The active download stopped because the user cancelled it.
    pub fn finish_cancelled(&mut self, kind: AiMaskModelKind) -> Option<u64> {
        if self.active == Some(kind) {
            self.active = None;
        }
        self.states.remove(&kind);
        self.tracked.retain(|&k| k != kind);
        self.refresh()
    }

    /// Cancel `kinds` (queued ones are dropped immediately; the caller signals the worker when
    /// `cancel_active` is set). Cancelling every pending download clears the banner.
    pub fn cancel(&mut self, kinds: &[AiMaskModelKind]) -> AiMaskCancelOutcome {
        let pending: Vec<AiMaskModelKind> = self
            .active
            .into_iter()
            .chain(self.queue.iter().copied())
            .collect();
        let cancels_everything = pending.iter().all(|k| kinds.contains(k));
        let cancel_active = self.active.is_some_and(|a| kinds.contains(&a));
        self.queue.retain(|k| !kinds.contains(k));
        for kind in kinds {
            if self.active != Some(*kind) {
                self.states.remove(kind);
            }
            self.tracked.retain(|k| k != kind);
        }
        if cancels_everything {
            self.tracked.clear();
            self.completed.clear();
            self.failed.clear();
            self.last_failure = None;
            self.banner = None;
        } else {
            self.refresh();
        }
        AiMaskCancelOutcome { cancel_active }
    }

    /// Cancel everything queued or running.
    pub fn cancel_all(&mut self) -> AiMaskCancelOutcome {
        let all: Vec<AiMaskModelKind> = self
            .active
            .into_iter()
            .chain(self.queue.iter().copied())
            .collect();
        self.cancel(&all)
    }

    /// Kinds a "Try Again" on the failed banner should re-queue.
    pub fn retry_kinds(&self, kinds: &[AiMaskModelKind]) -> Vec<AiMaskModelKind> {
        if kinds.is_empty() {
            self.failed.clone()
        } else {
            kinds.to_vec()
        }
    }

    pub fn dismiss(&mut self) {
        if self.is_idle() {
            self.tracked.clear();
            self.completed.clear();
            self.failed.clear();
            self.last_failure = None;
        }
        self.banner = None;
    }

    /// Clear a "Ready" banner after its delay, unless a newer banner replaced it.
    pub fn auto_dismiss(&mut self, generation: u64) -> bool {
        let is_ready = matches!(
            self.banner.as_ref().map(|b| &b.kind),
            Some(AiMaskDownloadBannerKind::Ready { .. })
        );
        if is_ready && self.ready_generation == generation {
            self.banner = None;
            self.tracked.clear();
            self.completed.clear();
            true
        } else {
            false
        }
    }

    /// Byte-weighted progress of `kind` within the batch.
    fn weighted_progress(&self, kind: AiMaskModelKind) -> f64 {
        let weight = kind.spec().total_bytes() as f64;
        match self.states.get(&kind) {
            Some(AiMaskModelInstallState::Installed) => weight,
            Some(AiMaskModelInstallState::Downloading { fraction, .. }) => {
                weight * f64::from(fraction.clamp(0.0, 1.0))
            }
            _ => 0.0,
        }
    }

    /// Recompute the banner. Returns `Some(generation)` when a new "Ready" banner appeared.
    fn refresh(&mut self) -> Option<u64> {
        if !self.is_idle() {
            let batch: Vec<AiMaskModelKind> = self.tracked.clone();
            let total: f64 = batch.iter().map(|k| k.spec().total_bytes() as f64).sum();
            let done: f64 = batch.iter().map(|&k| self.weighted_progress(k)).sum();
            let fraction = if total > 0.0 {
                (done / total).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let preparing = self.queue.is_empty()
                && self.active.is_some_and(|k| {
                    matches!(
                        self.states.get(&k),
                        Some(AiMaskModelInstallState::Downloading {
                            verifying: true,
                            ..
                        })
                    )
                });
            self.banner = Some(AiMaskDownloadBanner {
                kind: AiMaskDownloadBannerKind::Downloading {
                    kinds: batch,
                    fraction,
                    preparing,
                },
            });
            return None;
        }

        if !self.failed.is_empty() {
            self.banner = Some(AiMaskDownloadBanner {
                kind: AiMaskDownloadBannerKind::Failed {
                    kinds: self.failed.clone(),
                    message: self
                        .last_failure
                        .clone()
                        .unwrap_or_else(|| tr!("The model could not be downloaded.").to_string()),
                },
            });
            return None;
        }

        if !self.completed.is_empty() {
            let ready = AiMaskDownloadBanner {
                kind: AiMaskDownloadBannerKind::Ready {
                    kinds: self.completed.clone(),
                },
            };
            if self.banner.as_ref() != Some(&ready) {
                self.ready_generation = self.ready_generation.wrapping_add(1);
            }
            self.banner = Some(ready);
            return Some(self.ready_generation);
        }

        self.banner = None;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AiMaskModelKind::{Object, Sky, Subject};

    #[test]
    fn single_download_progresses_then_shows_ready_and_auto_dismisses() {
        let mut t = AiMaskDownloadTracker::default();
        assert!(t.enqueue(Sky));
        assert!(!t.enqueue(Sky), "duplicate requests are ignored");
        assert_eq!(t.pending_label(Sky).as_deref(), Some("Queued"));
        assert_eq!(t.start_next(), Some(Sky));
        t.set_progress(Sky, 0.5, false);
        assert_eq!(t.pending_label(Sky).as_deref(), Some("Downloading… 50%"));
        assert_eq!(t.pending_label(Subject), None);
        let banner = t.banner().unwrap().clone();
        assert_eq!(banner.title(), "Downloading Sky Model…");
        match banner.kind {
            AiMaskDownloadBannerKind::Downloading {
                fraction, preparing, ..
            } => {
                assert!((fraction - 0.5).abs() < 1e-4);
                assert!(!preparing);
            }
            other => panic!("unexpected banner {other:?}"),
        }

        t.set_progress(Sky, 1.0, true);
        assert!(matches!(
            t.banner().unwrap().kind,
            AiMaskDownloadBannerKind::Downloading {
                preparing: true,
                ..
            }
        ));
        assert_eq!(t.banner().unwrap().subtitle(), "Verifying and installing model…");

        let generation = t.finish(Sky, Ok(())).expect("ready banner should schedule dismissal");
        assert_eq!(t.banner().unwrap().title(), "Sky Model Ready");
        assert!(t.banner().unwrap().subtitle().contains("Masking tools can now be used"));
        assert!(!t.auto_dismiss(generation.wrapping_add(1)), "stale timers are ignored");
        assert!(t.auto_dismiss(generation));
        assert!(t.banner().is_none());
    }

    #[test]
    fn batch_progress_is_byte_weighted_across_models() {
        let mut t = AiMaskDownloadTracker::default();
        t.enqueue(Subject);
        t.enqueue(Sky);
        assert_eq!(t.start_next(), Some(Subject));
        assert_eq!(t.start_next(), None, "only one download runs at a time");
        t.finish(Subject, Ok(()));
        assert_eq!(t.start_next(), Some(Sky));
        t.set_progress(Sky, 0.0, false);
        let banner = t.banner().unwrap();
        assert_eq!(banner.title(), "Downloading Masking Models…");
        let expected = Subject.spec().total_bytes() as f64
            / (Subject.spec().total_bytes() + Sky.spec().total_bytes()) as f64;
        match &banner.kind {
            AiMaskDownloadBannerKind::Downloading { fraction, kinds, .. } => {
                assert_eq!(kinds, &vec![Subject, Sky]);
                assert!((f64::from(*fraction) - expected).abs() < 1e-3);
            }
            other => panic!("unexpected banner {other:?}"),
        }
        t.finish(Sky, Ok(()));
        assert_eq!(t.banner().unwrap().title(), "Masking Models Ready");
    }

    #[test]
    fn failure_shows_retryable_banner_and_retry_requeues_failed_kinds() {
        let mut t = AiMaskDownloadTracker::default();
        t.enqueue(Object);
        t.start_next();
        assert!(t.finish(Object, Err("curl: (6) Could not resolve host".into())).is_none());
        let banner = t.banner().unwrap().clone();
        assert_eq!(banner.title(), "Object Selection Model Download Failed");
        assert_eq!(banner.subtitle(), "curl: (6) Could not resolve host");
        assert_eq!(t.retry_kinds(&[]), vec![Object]);
        assert!(t.enqueue(Object));
        assert!(matches!(
            t.banner().unwrap().kind,
            AiMaskDownloadBannerKind::Downloading { .. }
        ));
    }

    #[test]
    fn cancelling_everything_clears_banner_and_signals_active_worker() {
        let mut t = AiMaskDownloadTracker::default();
        t.enqueue(Subject);
        t.enqueue(Object);
        t.start_next();
        let outcome = t.cancel(&[Subject, Object]);
        assert!(outcome.cancel_active);
        assert!(t.banner().is_none());
        // The worker then reports the cancellation; nothing reappears.
        assert!(t.finish_cancelled(Subject).is_none());
        assert!(t.banner().is_none());
        assert!(t.is_idle());
    }

    #[test]
    fn cancelling_a_queued_model_keeps_the_active_download_banner() {
        let mut t = AiMaskDownloadTracker::default();
        t.enqueue(Subject);
        t.enqueue(Sky);
        t.start_next();
        let outcome = t.cancel(&[Sky]);
        assert!(!outcome.cancel_active);
        assert!(!t.is_pending(Sky));
        match &t.banner().unwrap().kind {
            AiMaskDownloadBannerKind::Downloading { kinds, .. } => {
                assert_eq!(kinds, &vec![Subject]);
            }
            other => panic!("unexpected banner {other:?}"),
        }
    }

    #[test]
    fn dismiss_hides_failed_banner_and_new_batch_starts_clean() {
        let mut t = AiMaskDownloadTracker::default();
        t.enqueue(Sky);
        t.start_next();
        t.finish(Sky, Err("boom".into()));
        t.dismiss();
        assert!(t.banner().is_none());
        t.enqueue(Subject);
        match &t.banner().unwrap().kind {
            AiMaskDownloadBannerKind::Downloading { kinds, .. } => {
                assert_eq!(kinds, &vec![Subject], "previous failures are not carried over");
            }
            other => panic!("unexpected banner {other:?}"),
        }
    }
}
