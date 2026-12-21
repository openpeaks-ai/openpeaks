pub mod audio;
pub mod model;
pub mod transcribe;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::Serialize;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use self::model::ModelStore;

/// JSON status shared by the Whisper and dictation commands.
#[derive(Debug, Clone, Serialize)]
pub struct WhisperStatus {
    pub model_name: String,
    pub downloaded: bool,
    pub downloading: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub recording: bool,
    pub transcribing: bool,
}

/// Result of one dictated recording.
#[derive(Debug, Clone, Serialize)]
pub struct DictationResult {
    pub text: String,
}

/// Serializes as `{ "code": "...", "message": "..." }` for Tauri invoke rejections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SpeechError {
    code: String,
    message: String,
}

impl SpeechError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
        }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn model_missing() -> Self {
        Self::new(
            "model_missing",
            "Whisper Small is not downloaded. Download it in Settings first.",
        )
    }

    pub fn microphone_denied() -> Self {
        Self::new(
            "microphone_denied",
            "Microphone access was denied. Allow OpenPeaks in System Settings to dictate.",
        )
    }

    pub fn microphone_unavailable(message: impl Into<String>) -> Self {
        Self::new("microphone_unavailable", message)
    }

    pub fn unsupported_format(message: impl Into<String>) -> Self {
        Self::new("unsupported_format", message)
    }

    pub fn stream(message: impl Into<String>) -> Self {
        Self::new("stream", message)
    }

    pub fn empty_audio() -> Self {
        Self::new("empty_audio", "No audio was recorded. Try again.")
    }

    pub fn already_recording() -> Self {
        Self::new("already_recording", "Dictation is already recording.")
    }

    pub fn not_recording() -> Self {
        Self::new("not_recording", "Dictation is not recording.")
    }

    pub fn busy(message: impl Into<String>) -> Self {
        Self::new("busy", message)
    }

    pub fn download(message: impl Into<String>) -> Self {
        Self::new("download", message)
    }

    pub fn checksum(message: impl Into<String>) -> Self {
        Self::new("checksum", message)
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new("io", message)
    }

    pub fn transcription(message: impl Into<String>) -> Self {
        Self::new("transcription", message)
    }
}

impl fmt::Display for SpeechError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.message)
    }
}

impl std::error::Error for SpeechError {}

struct OperationState {
    capture: Option<audio::Capture>,
}

struct ActiveDownload {
    cancel: CancellationToken,
    done: watch::Receiver<bool>,
}

struct Flags {
    downloading: AtomicBool,
    downloaded_bytes: AtomicU64,
    recording: AtomicBool,
    transcribing: AtomicBool,
}

struct FlagReset<'a> {
    flag: &'a AtomicBool,
}

impl Drop for FlagReset<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

/// Serializes Whisper model downloads and dictation transitions for one app instance.
pub struct SpeechManager {
    store: ModelStore,
    transcriber: Arc<transcribe::Transcriber>,
    flags: Flags,
    operation: AsyncMutex<OperationState>,
    download: AsyncMutex<Option<ActiveDownload>>,
}

impl SpeechManager {
    pub fn new(model_dir: PathBuf) -> Self {
        Self {
            store: ModelStore::new(model_dir),
            transcriber: Arc::new(transcribe::Transcriber::new()),
            flags: Flags {
                downloading: AtomicBool::new(false),
                downloaded_bytes: AtomicU64::new(0),
                recording: AtomicBool::new(false),
                transcribing: AtomicBool::new(false),
            },
            operation: AsyncMutex::new(OperationState { capture: None }),
            download: AsyncMutex::new(None),
        }
    }

    /// Release the cached Whisper context and its GPU resources.
    pub fn clear_model_cache(&self) {
        self.transcriber.clear();
    }

    pub fn status(&self) -> WhisperStatus {
        let downloading = self.flags.downloading.load(Ordering::SeqCst);
        let downloaded = self.store.is_downloaded();
        let downloaded_bytes = if downloading {
            self.flags.downloaded_bytes.load(Ordering::SeqCst)
        } else if downloaded {
            model::MODEL_SIZE
        } else {
            0
        };
        WhisperStatus {
            model_name: model::MODEL_DISPLAY_NAME.to_owned(),
            downloaded,
            downloading,
            downloaded_bytes,
            total_bytes: model::MODEL_SIZE,
            recording: self.flags.recording.load(Ordering::SeqCst),
            transcribing: self.flags.transcribing.load(Ordering::SeqCst),
        }
    }

    /// Downloads the pinned model, sharing one in-flight operation across callers.
    pub async fn download(&self) -> Result<WhisperStatus, SpeechError> {
        let mut waiter = None;
        let cancel;
        let done_tx;
        {
            let mut slot = self.download.lock().await;
            if let Some(active) = slot.as_ref() {
                waiter = Some(active.done.clone());
                cancel = None;
                done_tx = None;
            } else {
                let token = CancellationToken::new();
                let (tx, rx) = watch::channel(false);
                *slot = Some(ActiveDownload {
                    cancel: token.clone(),
                    done: rx.clone(),
                });
                cancel = Some(token);
                done_tx = Some(tx);
            }
        }

        if let Some(mut done) = waiter {
            let _ = done.wait_for(|finished| *finished).await;
            return Ok(self.status());
        }

        let cancel =
            cancel.ok_or_else(|| SpeechError::download("Download state is unavailable."))?;
        let done_tx =
            done_tx.ok_or_else(|| SpeechError::download("Download state is unavailable."))?;

        self.flags.downloading.store(true, Ordering::SeqCst);
        self.flags.downloaded_bytes.store(0, Ordering::SeqCst);
        let result =
            model::download_model(&self.store, &self.flags.downloaded_bytes, &cancel).await;
        self.flags.downloading.store(false, Ordering::SeqCst);
        self.flags.downloaded_bytes.store(0, Ordering::SeqCst);
        {
            let mut slot = self.download.lock().await;
            *slot = None;
        }
        let _ = done_tx.send(true);

        match result {
            Ok(()) => Ok(self.status()),
            Err(_) if cancel.is_cancelled() => Ok(self.status()),
            Err(err) => Err(err),
        }
    }

    pub async fn cancel_download(&self) -> Result<WhisperStatus, SpeechError> {
        let active = {
            let slot = self.download.lock().await;
            slot.as_ref()
                .map(|active| (active.cancel.clone(), active.done.clone()))
        };
        if let Some((cancel, mut done)) = active {
            cancel.cancel();
            let _ = done.wait_for(|finished| *finished).await;
        }
        Ok(self.status())
    }

    pub async fn dictation_start(&self) -> Result<WhisperStatus, SpeechError> {
        if self.flags.recording.load(Ordering::SeqCst) {
            return Err(SpeechError::already_recording());
        }
        if self.flags.transcribing.load(Ordering::SeqCst) {
            return Err(SpeechError::busy("A transcription is already in progress."));
        }

        let mut operation = self.operation.lock().await;
        if self.flags.recording.load(Ordering::SeqCst) || operation.capture.is_some() {
            return Err(SpeechError::already_recording());
        }
        if self.flags.transcribing.load(Ordering::SeqCst) {
            return Err(SpeechError::busy("A transcription is already in progress."));
        }
        if !self.store.is_downloaded() {
            return Err(SpeechError::model_missing());
        }

        let granted = audio::request_microphone_access().await?;
        if !granted {
            return Err(SpeechError::microphone_denied());
        }

        let capture = audio::Capture::start()?;
        operation.capture = Some(capture);
        self.flags.recording.store(true, Ordering::SeqCst);

        // Overlap model load and fresh-state setup with recording. Stop uses the
        // same single-flight path and reports any real error to the UI.
        let transcriber = self.transcriber.clone();
        let model_path = self.store.model_path();
        tokio::task::spawn_blocking(move || {
            if let Err(err) = transcriber.warm_up(&model_path) {
                eprintln!("Whisper model warm-up failed: {err}");
            }
        });
        Ok(self.status())
    }

    pub async fn dictation_stop(&self) -> Result<DictationResult, SpeechError> {
        let mut operation = self.operation.lock().await;
        let Some(capture) = operation.capture.take() else {
            return Err(SpeechError::not_recording());
        };
        self.flags.recording.store(false, Ordering::SeqCst);
        self.flags.transcribing.store(true, Ordering::SeqCst);
        let reset = FlagReset {
            flag: &self.flags.transcribing,
        };

        let text = transcribe::transcribe_recording(
            self.transcriber.clone(),
            self.store.model_path(),
            capture,
        )
        .await?;
        drop(reset);
        Ok(DictationResult { text })
    }

    pub async fn dictation_cancel(&self) -> Result<WhisperStatus, SpeechError> {
        if self.flags.transcribing.load(Ordering::SeqCst) {
            return Err(SpeechError::busy("A transcription is already in progress."));
        }
        let mut operation = self.operation.lock().await;
        if self.flags.transcribing.load(Ordering::SeqCst) {
            return Err(SpeechError::busy("A transcription is already in progress."));
        }
        operation.capture = None;
        self.flags.recording.store(false, Ordering::SeqCst);
        Ok(self.status())
    }
}
