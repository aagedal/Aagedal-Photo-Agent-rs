//! Apple Speech on macOS: on-device `SFSpeechRecognizer` transcription of a recorded WAV, its
//! supported languages, and the microphone and speech-recognition permissions.
//!
//! SwiftUI's dictation uses `SpeechAnalyzer`/`SpeechTranscriber` (Swift-only APIs with no
//! Objective-C surface). This uses the older `SFSpeechRecognizer` with
//! `requiresOnDeviceRecognition`, which keeps audio on the Mac in the same way.
//!
//! Every call blocks while it waits for the system; run them off the UI thread. The usage
//! strings the prompts need are in `macos/Info.plist`, embedded into the binary by `build.rs`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::Bool;
use objc2_avf_audio::{AVAudioApplication, AVAudioApplicationRecordPermission};
use objc2_foundation::{NSError, NSLocale, NSOperationQueue, NSString, NSURL};
use objc2_speech::{
    SFSpeechRecognitionResult, SFSpeechRecognitionTaskHint, SFSpeechRecognizer,
    SFSpeechRecognizerAuthorizationStatus, SFSpeechURLRecognitionRequest,
};

use crate::dictation::TranscriptionBackend;

/// SwiftUI `DescriptionDictationModel.start`'s message.
pub const MICROPHONE_DENIED: &str = "Microphone access is disabled. Enable it for Photo Agent in System Settings → Privacy & Security → Microphone.";
pub const SPEECH_DENIED: &str = "Speech recognition access is disabled. Enable it for Photo Agent in System Settings → Privacy & Security → Speech Recognition.";
/// SwiftUI `VoiceMemoTranscriptionError` messages.
pub const UNSUPPORTED_LANGUAGE: &str =
    "The selected language is not supported by Apple on-device speech on this Mac.";
pub const LANGUAGE_NOT_READY: &str = "Download the selected on-device language before transcribing.";
pub const RECOGNITION_FAILED: &str = "Apple on-device speech could not finish this transcription.";

/// Takes the one value a completion block delivers, from whichever thread it runs on.
struct Once<T>(Mutex<Option<mpsc::Sender<T>>>);

impl<T> Once<T> {
    fn channel() -> (Self, mpsc::Receiver<T>) {
        let (tx, rx) = mpsc::channel();
        (Self(Mutex::new(Some(tx))), rx)
    }

    fn send(&self, value: T) {
        if let Some(tx) = self.0.lock().ok().and_then(|mut slot| slot.take()) {
            let _ = tx.send(value);
        }
    }
}

/// Asks for microphone access when it has not been decided yet (SwiftUI
/// `AVCaptureDevice.requestAccess(for: .audio)`). `true` when recording is allowed.
pub fn request_microphone_access() -> bool {
    autoreleasepool(|_| {
        let app = unsafe { AVAudioApplication::sharedInstance() };
        let permission = unsafe { app.recordPermission() };
        if permission == AVAudioApplicationRecordPermission::Granted {
            return true;
        }
        if permission == AVAudioApplicationRecordPermission::Denied {
            return false;
        }
        let (once, rx) = Once::channel();
        let block = RcBlock::new(move |granted: Bool| once.send(granted.as_bool()));
        unsafe { AVAudioApplication::requestRecordPermissionWithCompletionHandler(&block) };
        rx.recv().unwrap_or(false)
    })
}

/// Asks for speech-recognition access when it has not been decided yet.
pub fn request_speech_authorization() -> bool {
    let status = unsafe { SFSpeechRecognizer::authorizationStatus() };
    if status == SFSpeechRecognizerAuthorizationStatus::Authorized {
        return true;
    }
    if status != SFSpeechRecognizerAuthorizationStatus::NotDetermined {
        return false;
    }
    let (once, rx) = Once::channel();
    let block = RcBlock::new(move |status: SFSpeechRecognizerAuthorizationStatus| {
        once.send(status == SFSpeechRecognizerAuthorizationStatus::Authorized)
    });
    unsafe { SFSpeechRecognizer::requestAuthorization(&block) };
    rx.recv().unwrap_or(false)
}

/// Every language Apple speech recognition offers, as `(identifier, display name)` sorted by
/// name. Identifiers use underscores (`nb_NO`) like SwiftUI's stored value. Names are in the system language, like SwiftUI's
/// `Locale.current.localizedString(forIdentifier:)`.
pub fn supported_locales() -> Vec<(String, String)> {
    autoreleasepool(|_| {
        let current = NSLocale::currentLocale();
        let mut locales: Vec<(String, String)> = unsafe { SFSpeechRecognizer::supportedLocales() }
            .to_vec()
            .into_iter()
            .map(|locale| {
                let id = locale.localeIdentifier();
                let name = current.localizedStringForLocaleIdentifier(&id).to_string();
                // Foundation's `Locale.identifier` form (`nb_NO`), which SwiftUI stores.
                let id = id.to_string().replace('-', "_");
                let name = if name.is_empty() { id.clone() } else { name };
                (id, name)
            })
            .collect();
        locales.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
        locales
    })
}

/// Whether a language can be transcribed on this Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocaleStatus {
    /// On-device recognition is ready.
    Installed,
    /// Supported, but its on-device model is not on this Mac (System Settings → Keyboard →
    /// Dictation downloads it).
    NotInstalled,
    Unsupported,
}

fn recognizer(identifier: &str) -> Option<Retained<SFSpeechRecognizer>> {
    let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str(identifier));
    unsafe { SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale) }
}

pub fn locale_status(identifier: &str) -> LocaleStatus {
    autoreleasepool(|_| match recognizer(identifier) {
        None => LocaleStatus::Unsupported,
        Some(r) if unsafe { r.supportsOnDeviceRecognition() } => LocaleStatus::Installed,
        Some(_) => LocaleStatus::NotInstalled,
    })
}

/// Errors that mean "nothing was said" rather than a failure.
fn is_no_speech(domain: &str, code: isize) -> bool {
    domain == "kAFAssistantErrorDomain" && matches!(code, 203 | 1110)
}

/// On-device Apple Speech for one locale.
pub struct AppleSpeechBackend {
    pub locale: String,
}

impl TranscriptionBackend for AppleSpeechBackend {
    fn transcribe(&self, wav: &Path, _workspace: &Path, cancel: &AtomicBool) -> Result<String> {
        if !request_speech_authorization() {
            return Err(anyhow!(crate::l10n::tr(SPEECH_DENIED)));
        }
        autoreleasepool(|_| {
            let recognizer = recognizer(&self.locale).ok_or_else(|| anyhow!(crate::l10n::tr(UNSUPPORTED_LANGUAGE)))?;
            if !unsafe { recognizer.supportsOnDeviceRecognition() } {
                return Err(anyhow!(crate::l10n::tr(LANGUAGE_NOT_READY)));
            }
            // Results arrive on this queue instead of the main thread.
            let queue = NSOperationQueue::new();
            unsafe { recognizer.setQueue(&queue) };

            let url = NSURL::fileURLWithPath(&NSString::from_str(&wav.to_string_lossy()));
            let request = unsafe {
                SFSpeechURLRecognitionRequest::initWithURL(SFSpeechURLRecognitionRequest::alloc(), &url)
            };
            unsafe {
                request.setRequiresOnDeviceRecognition(true);
                request.setAddsPunctuation(true);
                request.setShouldReportPartialResults(false);
                request.setTaskHint(SFSpeechRecognitionTaskHint::Dictation);
            }

            let (once, rx) = Once::<std::result::Result<String, (String, isize, String)>>::channel();
            let handler = RcBlock::new(
                move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
                    if let Some(error) = unsafe { error.as_ref() } {
                        once.send(Err((
                            error.domain().to_string(),
                            error.code(),
                            error.localizedDescription().to_string(),
                        )));
                    } else if let Some(result) = unsafe { result.as_ref() }
                        && unsafe { result.isFinal() }
                    {
                        let text = unsafe { result.bestTranscription().formattedString() };
                        once.send(Ok(text.to_string()));
                    }
                },
            );
            let task = unsafe { recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler) };

            let started = Instant::now();
            loop {
                if cancel.load(Ordering::Relaxed) {
                    unsafe { task.cancel() };
                    return Ok(String::new());
                }
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(Ok(text)) => return Ok(text.trim().to_string()),
                    Ok(Err((domain, code, _))) if is_no_speech(&domain, code) => {
                        return Ok(String::new());
                    }
                    Ok(Err((_, _, message))) => {
                        return Err(anyhow!("{} {message}", crate::l10n::tr(RECOGNITION_FAILED)));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) if started.elapsed() < Duration::from_secs(300) => {}
                    Err(_) => {
                        unsafe { task.cancel() };
                        return Err(anyhow!(crate::l10n::tr(RECOGNITION_FAILED)));
                    }
                }
            }
        })
    }
}

