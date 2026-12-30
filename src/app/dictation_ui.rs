//! Description dictation: the mic button in the Description header and its popover, ported
//! from SwiftUI `MetadataPanel.toggleDescriptionDictation` / `insertDictatedDescription`,
//! `DescriptionQuickDictation` and `DescriptionTranscriptionView`.
//!
//! One dictation outlives the popover: clicking the mic again stops it, closing the popover
//! stops it, and the text is inserted when transcription finishes even if the popover is gone
//! by then. Only Cancel (Esc) throws the recording away.

use super::*;
use crate::audio_capture::Recorder;
use crate::dictation::{self, DictationSettings, ProviderChoice, SetupProblem, TranscriptionBackend};
use gpui::{AnyElement, Animation, AnimationExt, Transformation, anchored, deferred, percentage};
use std::ops::Range;
use std::time::Duration;

const RED: u32 = 0xef4444;
const SPINNER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.4" stroke-linecap="round"><path d="M12 3a9 9 0 1 0 9 9"/></svg>"##;
const POPOVER_WIDTH: f32 = 320.0;

/// SwiftUI's popover copy.
const HEARD_NOTHING: &str = "Nothing was heard. Try again a little closer to the microphone.";
const PHOTO_CHANGED: &str = "The selected photo changed while recording, so the text was copied to the clipboard instead of inserted.";
const APPLE_NEEDS_DOWNLOAD: &str = "Download this speech language first.";
const APPLE_NOT_READY: &str = "This speech language is not ready. Check Transcription Settings.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DictationPhase {
    #[default]
    Idle,
    /// Asking for microphone access and opening the microphone.
    Starting,
    Recording,
    Transcribing,
}

/// The editor captured when the mic was clicked, so a transcript cannot land in another
/// photo's text (SwiftUI `DescriptionTranscriptionSource`).
#[derive(Clone, Debug)]
pub(crate) struct DictationSource {
    path: PathBuf,
    load_generation: u64,
    original_description: String,
    /// The description's caret or selection when the mic was clicked, if it had focus.
    insertion_range: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DictationReadiness {
    Checking,
    Ready,
    NotReady { message: String, can_download: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DictationMenu {
    Provider,
    Language,
    Model,
}

/// Everything description dictation keeps on the app.
pub(crate) struct DictationState {
    popover_shown: bool,
    source: Option<DictationSource>,
    phase: DictationPhase,
    stop_requested: bool,
    auto_start_consumed: bool,
    error: Option<String>,
    heard_nothing: bool,
    show_settings: bool,
    open_menu: Option<DictationMenu>,
    settings: DictationSettings,
    readiness: DictationReadiness,
    has_checked: bool,
    apple_locales: Vec<(String, String)>,
    apple_locale_title: String,
    installed_models: Vec<&'static str>,
    /// Bumped whenever the form loads a different photo or selection (SwiftUI
    /// `editorBufferLoadID`).
    form_load_generation: u64,
    loaded_key: Option<(Option<PathBuf>, usize)>,
    recorder: Option<Recorder>,
    workspace: Option<PathBuf>,
    cancel: Arc<AtomicBool>,
    /// Bumped by every start and cancel so late results are dropped.
    run_generation: u64,
    readiness_generation: u64,
}

impl DictationState {
    pub(crate) fn new() -> Self {
        let settings = DictationSettings::load();
        Self {
            popover_shown: false,
            source: None,
            phase: DictationPhase::Idle,
            stop_requested: false,
            auto_start_consumed: false,
            error: None,
            heard_nothing: false,
            show_settings: false,
            open_menu: None,
            apple_locale_title: settings.apple_locale.clone(),
            settings,
            readiness: DictationReadiness::Checking,
            has_checked: false,
            apple_locales: Vec::new(),
            installed_models: Vec::new(),
            form_load_generation: 0,
            loaded_key: None,
            recorder: None,
            workspace: None,
            cancel: Arc::new(AtomicBool::new(false)),
            run_generation: 0,
            readiness_generation: 0,
        }
    }

    /// Called whenever the form reloads; a different photo or selection starts a new load.
    pub(crate) fn note_form_loaded(&mut self, primary: Option<PathBuf>, selection_len: usize) {
        let key = Some((primary, selection_len));
        if self.loaded_key != key {
            self.loaded_key = key;
            self.form_load_generation += 1;
        }
    }

    fn is_recording(&self) -> bool {
        self.phase == DictationPhase::Recording
    }

    /// Stop was pressed and the text is on its way (SwiftUI `isTranscribing`).
    fn is_transcribing(&self) -> bool {
        self.stop_requested && self.phase == DictationPhase::Transcribing
    }

    fn is_working(&self) -> bool {
        matches!(self.phase, DictationPhase::Starting | DictationPhase::Transcribing)
    }

    fn is_checking(&self) -> bool {
        !self.has_checked || self.readiness == DictationReadiness::Checking
    }

    fn is_ready(&self) -> bool {
        self.readiness == DictationReadiness::Ready
    }

    fn state_title(&self) -> &'static str {
        match self.phase {
            DictationPhase::Recording => "Listening…",
            DictationPhase::Transcribing if self.stop_requested => "Transcribing…",
            DictationPhase::Starting | DictationPhase::Transcribing => "Starting…",
            DictationPhase::Idle if self.is_checking() => "Getting ready…",
            DictationPhase::Idle if !self.is_ready() => "Set up transcription",
            DictationPhase::Idle => "Ready to record",
        }
    }

    fn settings_summary(&self) -> String {
        match self.settings.provider() {
            ProviderChoice::AppleSpeech => format!("{} · Apple Speech", self.apple_locale_title),
            ProviderChoice::Whisper => format!(
                "{} · {}",
                dictation::whisper_language_title(&self.settings.whisper_language),
                self.settings.whisper_model().title
            ),
            ProviderChoice::CustomWhisper => format!(
                "{} · Custom Whisper",
                dictation::whisper_language_title(&self.settings.whisper_language)
            ),
        }
    }

    /// Stops the microphone and deletes the recording folder.
    fn discard_recording(&mut self) {
        self.recorder = None;
        if let Some(dir) = self.workspace.take() {
            dictation::remove_workspace(&dir);
        }
    }
}

/// What a readiness check found.
struct ReadinessReport {
    readiness: DictationReadiness,
    apple_locales: Option<Vec<(String, String)>>,
    resolved_locale: Option<(String, String)>,
    installed_models: Option<Vec<&'static str>>,
}

fn check_readiness(settings: &DictationSettings) -> ReadinessReport {
    match settings.provider() {
        #[cfg(target_os = "macos")]
        ProviderChoice::AppleSpeech => {
            use crate::apple_speech::{self, LocaleStatus};
            let locales = apple_speech::supported_locales();
            let ids: Vec<String> = locales.iter().map(|(id, _)| id.clone()).collect();
            let resolved = dictation::resolve_locale(&settings.apple_locale, &ids);
            let readiness = match resolved.as_deref().map(apple_speech::locale_status) {
                Some(LocaleStatus::Installed) => DictationReadiness::Ready,
                Some(LocaleStatus::NotInstalled) => DictationReadiness::NotReady {
                    message: APPLE_NEEDS_DOWNLOAD.into(),
                    can_download: true,
                },
                _ => DictationReadiness::NotReady { message: APPLE_NOT_READY.into(), can_download: false },
            };
            let resolved_locale = resolved.map(|id| {
                let title = locales
                    .iter()
                    .find(|(l, _)| *l == id)
                    .map_or_else(|| id.clone(), |(_, t)| t.clone());
                (id, title)
            });
            ReadinessReport { readiness, apple_locales: Some(locales), resolved_locale, installed_models: None }
        }
        provider => {
            let installed_models = (provider == ProviderChoice::Whisper)
                .then(dictation::installed_whisper_model_ids);
            let readiness = match dictation::ffmpeg_backend(settings) {
                Ok(_) => DictationReadiness::Ready,
                Err(problem) => DictationReadiness::NotReady {
                    message: problem.message().into(),
                    can_download: false,
                },
            };
            ReadinessReport { readiness, apple_locales: None, resolved_locale: None, installed_models }
        }
    }
}

fn backend_for(settings: &DictationSettings) -> std::result::Result<Box<dyn TranscriptionBackend>, String> {
    match settings.provider() {
        #[cfg(target_os = "macos")]
        ProviderChoice::AppleSpeech => Ok(Box::new(crate::apple_speech::AppleSpeechBackend {
            locale: settings.apple_locale.clone(),
        })),
        _ => dictation::ffmpeg_backend(settings)
            .map(|b| Box::new(b) as Box<dyn TranscriptionBackend>)
            .map_err(|p: SetupProblem| p.message().to_string()),
    }
}

/// Microphone access (macOS asks the first time).
fn request_microphone_access() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::apple_speech::request_microphone_access()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// SwiftUI `ByteCountFormatter` with `.file` style, near enough for model sizes.
fn file_size_label(bytes: u64) -> String {
    let bytes = bytes as f64;
    if bytes >= 1e9 {
        format!("{:.2} GB", bytes / 1e9)
    } else {
        format!("{:.1} MB", bytes / 1e6)
    }
}

impl PhotoApp {
    /// The photo a dictation would go into: exactly one photo, not a batch.
    fn dictation_target(&self) -> Option<PathBuf> {
        if self.selected_indices.len() > 1 {
            return None;
        }
        self.primary_photo_path()
    }

    /// The description's mic: the first click opens the popover and starts recording, the next
    /// one stops and inserts the text.
    pub(super) fn toggle_description_dictation(&mut self, cx: &mut Context<Self>) {
        if self.dictation.is_recording() {
            self.stop_dictation(cx);
            self.dictation.popover_shown = false;
            cx.notify();
            return;
        }
        if self.dictation.is_transcribing() {
            return;
        }
        let Some(path) = self.dictation_target() else {
            return;
        };
        let current = self.form.description.value.clone();
        // The caret, when the description is being edited; otherwise append.
        let insertion_range = (self.active_input == Some(InputFieldId::Description)).then(|| {
            let buf = &self.form.description;
            buf.selected_range().map_or(buf.cursor..buf.cursor, |(s, e)| s..e)
        });
        let source = DictationSource {
            path,
            load_generation: self.dictation.form_load_generation,
            original_description: current,
            insertion_range,
        };
        self.begin_dictation(source, cx);
    }

    /// Opens the popover for a new dictation; it starts recording once the provider is ready.
    fn begin_dictation(&mut self, source: DictationSource, cx: &mut Context<Self>) {
        if self.dictation.phase != DictationPhase::Idle {
            self.cancel_dictation_work();
        }
        let d = &mut self.dictation;
        d.source = Some(source);
        d.stop_requested = false;
        d.auto_start_consumed = false;
        d.error = None;
        d.heard_nothing = false;
        d.show_settings = false;
        d.open_menu = None;
        d.popover_shown = true;
        d.has_checked = false;
        d.settings = DictationSettings::load();
        self.check_dictation_readiness(cx);
        cx.notify();
    }

    /// Checks whether the selected provider can record, and starts recording the first time it
    /// can for this dictation (SwiftUI `checkReadiness`).
    fn check_dictation_readiness(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
        d.readiness = DictationReadiness::Checking;
        d.readiness_generation += 1;
        let generation = d.readiness_generation;
        let settings = d.settings.clone();
        cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move { check_readiness(&settings) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let d = &mut app.dictation;
                if d.readiness_generation != generation {
                    return;
                }
                d.readiness = report.readiness;
                if let Some(locales) = report.apple_locales {
                    d.apple_locales = locales;
                }
                if let Some((id, title)) = report.resolved_locale {
                    if d.settings.apple_locale != id {
                        d.settings.apple_locale = id.clone();
                        let _ = DictationSettings::save_apple_locale(crate::swift_defaults::shared(), &id);
                    }
                    d.apple_locale_title = title;
                }
                if let Some(models) = report.installed_models {
                    d.installed_models = models;
                }
                d.has_checked = true;
                if d.popover_shown && !d.auto_start_consumed && d.is_ready() {
                    app.start_dictation_recording(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_dictation_recording(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
        if d.source.is_none() || d.phase != DictationPhase::Idle {
            return;
        }
        d.auto_start_consumed = true;
        d.stop_requested = false;
        d.error = None;
        d.heard_nothing = false;
        d.open_menu = None;
        d.phase = DictationPhase::Starting;
        d.run_generation += 1;
        d.cancel = Arc::new(AtomicBool::new(false));
        let generation = d.run_generation;
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    if !request_microphone_access() {
                        return Err(MICROPHONE_DENIED.to_string());
                    }
                    dictation::create_workspace(&dictation::real_temp_dir()).map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let d = &mut app.dictation;
                if d.run_generation != generation || d.phase != DictationPhase::Starting {
                    if let Ok(dir) = prepared {
                        dictation::remove_workspace(&dir);
                    }
                    return;
                }
                match prepared.and_then(|dir| match Recorder::start() {
                    Ok(recorder) => Ok((dir, recorder)),
                    Err(e) => {
                        dictation::remove_workspace(&dir);
                        Err(e.to_string())
                    }
                }) {
                    Ok((dir, recorder)) => {
                        d.workspace = Some(dir);
                        d.recorder = Some(recorder);
                        d.phase = DictationPhase::Recording;
                    }
                    Err(message) => {
                        d.error = Some(message);
                        d.phase = DictationPhase::Idle;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Stops recording; the text is inserted when transcription finishes.
    fn stop_dictation(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
        if !d.is_recording() {
            return;
        }
        let (Some(recorder), Some(workspace)) = (d.recorder.take(), d.workspace.take()) else {
            d.discard_recording();
            d.phase = DictationPhase::Idle;
            return;
        };
        d.stop_requested = true;
        d.error = None;
        d.phase = DictationPhase::Transcribing;
        let generation = d.run_generation;
        let cancel = d.cancel.clone();
        let settings = d.settings.clone();
        let captured = recorder.stop();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let result = (|| {
                        let audio = captured.map_err(|e| e.to_string())?;
                        let wav = workspace.join("dictation.wav");
                        audio.write_wav(&wav).map_err(|e| e.to_string())?;
                        let backend = backend_for(&settings)?;
                        backend
                            .transcribe(&wav, &workspace, &cancel)
                            .map_err(|e| e.to_string())
                    })();
                    dictation::remove_workspace(&workspace);
                    result
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.dictation.run_generation == generation {
                    app.finish_dictation(result, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Cancels recording or transcription without touching the popover.
    fn cancel_dictation_work(&mut self) {
        let d = &mut self.dictation;
        d.stop_requested = false;
        d.cancel.store(true, Ordering::Relaxed);
        d.run_generation += 1;
        d.discard_recording();
        d.phase = DictationPhase::Idle;
    }

    /// Throws the recording (or transcription) away (Esc).
    fn cancel_dictation(&mut self, cx: &mut Context<Self>) {
        self.cancel_dictation_work();
        self.dictation.popover_shown = false;
        cx.notify();
    }

    /// The popover closed some other way than Cancel: a recording counts as done.
    fn dictation_popover_closed(&mut self, cx: &mut Context<Self>) {
        if !self.dictation.popover_shown {
            return;
        }
        self.dictation.popover_shown = false;
        self.dictation.open_menu = None;
        if self.dictation.is_recording() {
            self.stop_dictation(cx);
        } else if self.dictation.phase == DictationPhase::Starting {
            // Still starting the microphone: nothing was said yet.
            self.cancel_dictation_work();
        }
        cx.notify();
    }

    fn finish_dictation(&mut self, result: std::result::Result<String, String>, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
        d.phase = DictationPhase::Idle;
        if !d.stop_requested {
            return;
        }
        d.stop_requested = false;
        let text = match result {
            Ok(text) => text.trim().to_string(),
            Err(message) => {
                d.error = Some(message);
                d.popover_shown = true;
                cx.notify();
                return;
            }
        };
        let Some(source) = d.source.clone().filter(|_| !text.is_empty()) else {
            d.heard_nothing = true;
            d.popover_shown = true;
            cx.notify();
            return;
        };
        if self.insert_dictated_description(&text, &source, cx) {
            self.dictation.popover_shown = false;
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.dictation.error = Some(PHOTO_CHANGED.to_string());
            self.dictation.popover_shown = true;
        }
        cx.notify();
    }

    /// Puts dictated text into the description: at the caret the description had when the mic
    /// was clicked (if the text has not changed since), else at the end, with a space between
    /// it and the neighbouring words.
    fn insert_dictated_description(
        &mut self,
        dictated: &str,
        source: &DictationSource,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.dictation_target().as_deref() != Some(source.path.as_path())
            || self.dictation.form_load_generation != source.load_generation
        {
            return false;
        }
        let current = self.form.description.value.clone();
        let selection = dictation::insertion_selection(
            &current,
            &source.original_description,
            source.insertion_range.clone(),
        );
        let Some(edit) = dictation::insert(dictated, &current, selection) else {
            return false;
        };
        let buf = &mut self.form.description;
        buf.cursor = edit.range.end;
        buf.anchor = (!edit.range.is_empty()).then_some(edit.range.start);
        buf.insert_str(&edit.insertion);
        self.form.mark_touched(InputFieldId::Description);
        self.track_provenance_for_form_edit(InputFieldId::Description, &current, &edit.text);
        self.maybe_auto_save_dirty_form(cx);
        true
    }

    /// Return records or stops and Esc cancels or closes while the popover is open.
    pub(super) fn dictation_handles_key(
        &mut self,
        key: &str,
        modifiers: &gpui::Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.dictation.popover_shown
            || modifiers.platform
            || modifiers.control
            || modifiers.alt
            || modifiers.shift
        {
            return false;
        }
        match key {
            "escape" if self.dictation.open_menu.is_some() => {
                self.dictation.open_menu = None;
                cx.notify();
                true
            }
            "escape" => {
                if self.dictation.phase == DictationPhase::Idle {
                    self.dictation_popover_closed(cx);
                } else {
                    self.cancel_dictation(cx);
                }
                true
            }
            "enter" => {
                let d = &self.dictation;
                if d.is_recording() {
                    self.stop_dictation(cx);
                } else if d.phase == DictationPhase::Idle && d.is_ready() && !d.is_checking() {
                    self.start_dictation_recording(cx);
                    cx.notify();
                }
                true
            }
            _ => false,
        }
    }

    fn set_dictation_provider(&mut self, choice: ProviderChoice, cx: &mut Context<Self>) {
        self.dictation.open_menu = None;
        if self.dictation.settings.stored_provider == choice {
            cx.notify();
            return;
        }
        self.dictation.settings.stored_provider = choice;
        let _ = DictationSettings::save_provider(crate::swift_defaults::shared(), choice);
        self.check_dictation_readiness(cx);
        cx.notify();
    }

    fn set_dictation_language(&mut self, id: String, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
        d.open_menu = None;
        let defaults = crate::swift_defaults::shared();
        if d.settings.provider() == ProviderChoice::AppleSpeech {
            if let Some((_, title)) = d.apple_locales.iter().find(|(l, _)| *l == id) {
                d.apple_locale_title = title.clone();
            }
            d.settings.apple_locale = id.clone();
            let _ = DictationSettings::save_apple_locale(defaults, &id);
            self.check_dictation_readiness(cx);
        } else {
            d.settings.whisper_language = id.clone();
            let _ = DictationSettings::save_whisper_language(defaults, &id);
        }
        cx.notify();
    }

    fn set_dictation_model(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.dictation.open_menu = None;
        if self.dictation.settings.whisper_model_id != id {
            self.dictation.settings.whisper_model_id = id.to_string();
            let _ = DictationSettings::save_whisper_model(crate::swift_defaults::shared(), id);
            self.check_dictation_readiness(cx);
        }
        cx.notify();
    }

    fn toggle_dictation_menu(&mut self, menu: DictationMenu, cx: &mut Context<Self>) {
        self.dictation.open_menu = if self.dictation.open_menu == Some(menu) { None } else { Some(menu) };
        cx.notify();
    }

    // MARK: - Rendering

    /// The mic button in the Description header, with the popover anchored under it.
    pub(super) fn render_dictation_mic_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.dictation;
        let recording = d.is_recording();
        let transcribing = d.is_transcribing();
        let disabled = transcribing || (!recording && self.dictation_target().is_none());
        let glyph: AnyElement = if recording {
            icons::icon(icons::MIC_FILL, 11.5, RED).into_any_element()
        } else if transcribing {
            spinner("dictation-mic-spinner", 11.0, TEXT_MUTED)
        } else {
            icons::icon(icons::MIC, 11.5, TEXT_MUTED).into_any_element()
        };
        div()
            .relative()
            .child(
                div()
                    .id("metadata.description.transcribe")
                    .size(px(18.0))
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(disabled, |b| b.opacity(0.4))
                    .when(!disabled, |b| {
                        b.cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .on_click(cx.listener(|app, _, _, cx| app.toggle_description_dictation(cx)))
                    })
                    .tooltip(make_tooltip(if recording {
                        "Stop and insert the text"
                    } else {
                        "Dictate into the description"
                    }))
                    .child(glyph),
            )
            .when(d.popover_shown, |wrapper| {
                wrapper.child(
                    deferred(
                        anchored()
                            .anchor(gpui::Anchor::TopRight)
                            .offset(point(px(18.0), px(22.0)))
                            .snap_to_window_with_margin(px(8.0))
                            .child(self.render_dictation_popover(cx)),
                    )
                    .with_priority(2),
                )
            })
    }

    fn render_dictation_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.dictation;
        let show_panel = d.show_settings || (d.has_checked && !d.is_ready() && !d.is_checking());
        let message: Option<(String, bool)> = d
            .error
            .clone()
            .map(|e| (e, true))
            .or_else(|| d.heard_nothing.then(|| (HEARD_NOTHING.to_string(), false)));
        div()
            .id("dictation-popover")
            .occlude()
            .w(px(POPOVER_WIDTH))
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .rounded_lg()
            .bg(rgb(0x232328))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|app, _, _, cx| app.dictation_popover_closed(cx)))
            .child(self.render_dictation_status_row(cx))
            .when(show_panel, |col| col.child(self.render_dictation_settings_panel(cx)))
            .when_some(message, |col, (text, is_error)| {
                col.child(
                    div()
                        .text_xs()
                        .text_color(rgb(if is_error { RED } else { TEXT_SECONDARY }))
                        .child(text),
                )
            })
    }

    fn render_dictation_status_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.dictation;
        let indicator: AnyElement = if d.is_recording() {
            icons::icon(icons::AUDIO_WAVEFORM, 16.0, RED)
                .with_animation(
                    "dictation-listening",
                    Animation::new(Duration::from_millis(900)).repeat(),
                    |svg, delta| svg.opacity(0.45 + 0.55 * (1.0 - (delta * 2.0 - 1.0).abs())),
                )
                .into_any_element()
        } else if d.is_working() || d.is_checking() {
            spinner("dictation-status-spinner", 14.0, TEXT_SECONDARY)
        } else {
            icons::icon(icons::MIC, 15.0, TEXT_SECONDARY).into_any_element()
        };
        let gear_tip = if d.show_settings {
            "Hide transcription settings"
        } else {
            "Change provider, model or language"
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(20.0)).flex().justify_center().child(indicator))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(d.state_title()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .truncate()
                            .child(d.settings_summary()),
                    ),
            )
            .child(
                icon_button("dictation-gear", icons::SETTINGS, 14.0, TEXT_SECONDARY, gear_tip, true)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.dictation.show_settings = !app.dictation.show_settings;
                        app.dictation.open_menu = None;
                        cx.notify();
                    })),
            )
            .children(self.render_dictation_action_buttons(cx))
    }

    fn render_dictation_action_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = &self.dictation;
        let cancel = || {
            icon_button("dictation-cancel", icons::XMARK_CIRCLE, 17.0, TEXT_SECONDARY, "Cancel without inserting (Esc)", true)
                .on_click(cx.listener(|app, _, _, cx| app.cancel_dictation(cx)))
                .into_any_element()
        };
        if d.is_recording() {
            vec![
                icon_button(
                    "dictation-stop",
                    icons::STOP_CIRCLE_FILL,
                    20.0,
                    RED,
                    "Stop and insert the text (Return, or click the mic again)",
                    true,
                )
                .on_click(cx.listener(|app, _, _, cx| app.stop_dictation(cx)))
                .into_any_element(),
                cancel(),
            ]
        } else if d.is_working() {
            vec![cancel()]
        } else {
            let can_record = d.is_ready() && !d.is_checking();
            vec![
                icon_button("dictation-record", icons::RECORD_CIRCLE, 20.0, TEXT_PRIMARY, "Record (Return)", can_record)
                    .when(can_record, |b| {
                        b.on_click(cx.listener(|app, _, _, cx| {
                            app.start_dictation_recording(cx);
                            cx.notify();
                        }))
                    })
                    .into_any_element(),
                icon_button("dictation-close", icons::XMARK_CIRCLE, 17.0, TEXT_SECONDARY, "Close (Esc)", true)
                    .on_click(cx.listener(|app, _, _, cx| app.dictation_popover_closed(cx)))
                    .into_any_element(),
            ]
        }
    }

    fn render_dictation_settings_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.dictation;
        let busy = d.phase != DictationPhase::Idle;
        let provider = d.settings.provider();
        let provider_options: Vec<(String, String)> = ProviderChoice::available()
            .into_iter()
            .map(|c| (c.raw_value().to_string(), c.title().to_string()))
            .collect();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded_lg()
            .bg(rgba(0xffffff0a))
            .child(self.render_dictation_picker(
                DictationMenu::Provider,
                "Provider",
                provider.title().to_string(),
                vec![(None, provider_options)],
                provider.raw_value(),
                busy,
                cx,
            ));
        let not_ready = match &d.readiness {
            DictationReadiness::NotReady { message, can_download } if d.has_checked => {
                Some((message.clone(), *can_download))
            }
            _ => None,
        };
        match provider {
            ProviderChoice::AppleSpeech => {
                panel = panel.child(self.render_dictation_picker(
                    DictationMenu::Language,
                    "Language",
                    d.apple_locale_title.clone(),
                    vec![(None, d.apple_locales.clone())],
                    &d.settings.apple_locale,
                    busy,
                    cx,
                ));
                if let Some((message, can_download)) = not_ready {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().flex_1().text_xs().text_color(rgb(TEXT_SECONDARY)).child(message))
                            .when(can_download, |row| {
                                row.child(small_button("dictation-download-language", "Download").on_click(
                                    cx.listener(|_, _, _, _| open_dictation_language_settings()),
                                ))
                            }),
                    );
                }
            }
            ProviderChoice::Whisper => {
                let model = d.settings.whisper_model();
                let downloaded: Vec<(String, String)> = dictation::WHISPER_CATALOG
                    .iter()
                    .filter(|m| d.installed_models.contains(&m.id))
                    .map(|m| (m.id.to_string(), m.title.to_string()))
                    .collect();
                let available: Vec<(String, String)> = dictation::WHISPER_CATALOG
                    .iter()
                    .filter(|m| !d.installed_models.contains(&m.id))
                    .map(|m| (m.id.to_string(), format!("{} ({})", m.title, file_size_label(m.byte_count))))
                    .collect();
                let mut sections = Vec::new();
                if !downloaded.is_empty() {
                    sections.push((Some("Downloaded"), downloaded));
                }
                // A model can only be swapped for one that is already here while recording.
                if !available.is_empty() && !d.is_recording() {
                    sections.push((Some("Available to Download"), available));
                }
                panel = panel
                    .child(self.render_dictation_picker(
                        DictationMenu::Model,
                        "Model",
                        model.title.to_string(),
                        sections,
                        model.id,
                        d.is_working() || d.is_checking(),
                        cx,
                    ))
                    .child(self.render_whisper_language_picker(cx));
                if let Some((message, _)) = not_ready {
                    panel = panel.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(message));
                }
            }
            ProviderChoice::CustomWhisper => {
                panel = panel.child(self.render_whisper_language_picker(cx));
                if let Some((message, _)) = not_ready {
                    panel = panel.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(message));
                }
            }
        }
        panel
    }

    fn render_whisper_language_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.dictation;
        let options: Vec<(String, String)> = dictation::whisper_languages()
            .into_iter()
            .map(|(id, title)| (id.to_string(), title.to_string()))
            .collect();
        self.render_dictation_picker(
            DictationMenu::Language,
            "Language",
            dictation::whisper_language_title(&d.settings.whisper_language),
            vec![(None, options)],
            &d.settings.whisper_language,
            d.is_working(),
            cx,
        )
    }

    /// A labelled pop-up button; its options open in a scrolling list underneath.
    #[allow(clippy::too_many_arguments)]
    fn render_dictation_picker(
        &self,
        menu: DictationMenu,
        label: &'static str,
        value: String,
        sections: Vec<(Option<&'static str>, Vec<(String, String)>)>,
        selected: &str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = !disabled && self.dictation.open_menu == Some(menu);
        let mut column = div().flex().flex_col().gap(px(4.0)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().w(px(62.0)).text_xs().text_color(rgb(TEXT_SECONDARY)).child(label))
                .child(
                    div()
                        .id(SharedString::from(format!("dictation-picker-{menu:?}")))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.0))
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded_md()
                        .bg(rgb(BG_INPUT))
                        .border_1()
                        .border_color(rgb(if open { ACCENT_BLUE } else { BORDER_SUBTLE }))
                        .text_xs()
                        .text_color(rgb(TEXT_PRIMARY))
                        .when(disabled, |b| b.opacity(0.5))
                        .when(!disabled, |b| {
                            b.cursor_pointer()
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .on_click(cx.listener(move |app, _, _, cx| app.toggle_dictation_menu(menu, cx)))
                        })
                        .child(div().min_w_0().truncate().child(value))
                        .child(icons::icon(icons::CHEVRON_DOWN, 10.0, TEXT_MUTED)),
                ),
        );
        if open {
            let mut list = div()
                .id(SharedString::from(format!("dictation-menu-{menu:?}")))
                .ml(px(70.0))
                .max_h(px(180.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .py(px(3.0))
                .rounded_md()
                .bg(rgb(0x1b1b1f))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE));
            for (header, options) in sections {
                if let Some(header) = header {
                    list = list.child(
                        div()
                            .px(px(8.0))
                            .pt(px(4.0))
                            .pb(px(2.0))
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(header),
                    );
                }
                for (id, title) in options {
                    let is_selected = id == selected;
                    let element_id = SharedString::from(format!("dictation-option-{menu:?}-{id}"));
                    list = list.child(
                        div()
                            .id(element_id)
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(8.0))
                            .py(px(3.0))
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba((ACCENT_BLUE << 8) | 0x40)))
                            .child(div().w(px(11.0)).when(is_selected, |c| {
                                c.child(icons::icon(icons::CHECK, 10.0, TEXT_PRIMARY))
                            }))
                            .child(div().min_w_0().truncate().child(title))
                            .on_click(cx.listener(move |app, _, _, cx| match menu {
                                DictationMenu::Provider => {
                                    if let Some(choice) = ProviderChoice::from_raw_value(&id) {
                                        app.set_dictation_provider(choice, cx);
                                    }
                                }
                                DictationMenu::Language => app.set_dictation_language(id.clone(), cx),
                                DictationMenu::Model => {
                                    if let Some(model) = dictation::whisper_model(&id) {
                                        app.set_dictation_model(model.id, cx);
                                    }
                                }
                            })),
                    );
                }
            }
            column = column.child(list);
        }
        column.into_any_element()
    }
}

/// SwiftUI asks the user to download Apple's speech language in the popover; on macOS the
/// on-device models `SFSpeechRecognizer` uses are managed under Keyboard → Dictation.
fn open_dictation_language_settings() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.Keyboard-Settings.extension")
            .spawn();
    }
}

#[cfg(target_os = "macos")]
const MICROPHONE_DENIED: &str = crate::apple_speech::MICROPHONE_DENIED;
#[cfg(not(target_os = "macos"))]
const MICROPHONE_DENIED: &str = "Microphone access is disabled.";

fn spinner(id: &'static str, size: f32, color: u32) -> AnyElement {
    icons::icon(SPINNER, size, color)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900)).repeat(),
            |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
}

fn icon_button(
    id: &'static str,
    glyph: &'static [u8],
    size: f32,
    color: u32,
    tooltip: &'static str,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .p(px(2.0))
        .rounded_md()
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |b| b.cursor_pointer().hover(|s| s.bg(rgb(BG_CARD_HOVER))))
        .when(!enabled, |b| b.opacity(0.4))
        .tooltip(make_tooltip(tooltip))
        .child(icons::icon(glyph, size, color))
}

fn small_button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px(px(8.0))
        .py(px(2.0))
        .rounded_md()
        .bg(rgb(BG_CARD))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .text_xs()
        .text_color(rgb(TEXT_PRIMARY))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> DictationState {
        let mut s = DictationState::new();
        s.settings = DictationSettings {
            stored_provider: ProviderChoice::Whisper,
            apple_locale: "nb_NO".into(),
            whisper_language: "no".into(),
            whisper_model_id: "nb-small".into(),
            translate: false,
            use_gpu: true,
            use_vad: true,
        };
        s
    }

    #[test]
    fn status_titles_follow_swiftui_order() {
        let mut s = state();
        assert_eq!(s.state_title(), "Getting ready…");
        s.has_checked = true;
        s.readiness = DictationReadiness::NotReady { message: "x".into(), can_download: false };
        assert_eq!(s.state_title(), "Set up transcription");
        s.readiness = DictationReadiness::Ready;
        assert_eq!(s.state_title(), "Ready to record");
        s.phase = DictationPhase::Starting;
        assert_eq!(s.state_title(), "Starting…");
        s.phase = DictationPhase::Recording;
        assert_eq!(s.state_title(), "Listening…");
        s.phase = DictationPhase::Transcribing;
        s.stop_requested = true;
        assert_eq!(s.state_title(), "Transcribing…");
        assert!(s.is_transcribing());
    }

    #[test]
    fn summaries_name_language_and_engine() {
        let mut s = state();
        assert_eq!(s.settings_summary(), "Norwegian · Norwegian Small (NbAiLab)");
        s.settings.stored_provider = ProviderChoice::CustomWhisper;
        assert_eq!(s.settings_summary(), "Norwegian · Custom Whisper");
        if cfg!(target_os = "macos") {
            s.settings.stored_provider = ProviderChoice::AppleSpeech;
            s.apple_locale_title = "norsk bokmål (Norge)".into();
            assert_eq!(s.settings_summary(), "norsk bokmål (Norge) · Apple Speech");
        }
    }

    #[test]
    fn form_loads_only_count_when_the_photo_or_selection_changes() {
        let mut s = state();
        let a = Some(PathBuf::from("/p/a.jpg"));
        s.note_form_loaded(a.clone(), 1);
        let first = s.form_load_generation;
        s.note_form_loaded(a.clone(), 1);
        assert_eq!(s.form_load_generation, first);
        s.note_form_loaded(Some(PathBuf::from("/p/b.jpg")), 1);
        s.note_form_loaded(a, 1);
        assert_eq!(s.form_load_generation, first + 2);
    }

    #[test]
    fn model_sizes_read_like_finder() {
        assert_eq!(file_size_label(77_691_713), "77.7 MB");
        assert_eq!(file_size_label(1_624_555_275), "1.62 GB");
    }
}
