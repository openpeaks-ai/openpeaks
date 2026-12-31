use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use tinyasr::{DEFAULT_BEAM, DEFAULT_CONTEXT_SCORE, Files, Models, Transcription, Word, lid};

use super::SpeechError;
use super::model::{LANGUAGE_ID, RECOGNIZER, VOICE_ACTIVITY};

const WORKER_THREADS: usize = 4;

/// Training terms the decoder is biased toward in every language.
const TRAINING_TERMS: [&str; 6] = ["FTP", "TSS", "RPE", "VO2 max", "sweet spot", "threshold"];

/// The loaded models. Read-only, so every recording starts from a clean state.
struct Engine {
    recognizer: Models,
    language_id: lid::Model,
}

impl Engine {
    fn load(model_dir: &Path) -> Result<Self, SpeechError> {
        let load_error = |err: &str| {
            SpeechError::transcription(format!("Could not load the dictation model: {err}"))
        };
        let vad = VOICE_ACTIVITY.load(model_dir)?;
        let mut recognizer = Models::load(Files {
            asr: &RECOGNIZER.load(model_dir)?,
            vad: &vad,
        })
        .map_err(load_error)?;
        recognizer.set_threads(WORKER_THREADS);
        let mut language_id =
            lid::Model::from_bytes(&LANGUAGE_ID.load(model_dir)?).map_err(load_error)?;
        language_id.set_vad(&vad).map_err(load_error)?;
        language_id.set_threads(WORKER_THREADS);
        Ok(Self {
            recognizer,
            language_id,
        })
    }

    /// Returns an empty transcript when the recording contains no speech.
    fn transcribe(&self, samples: &[f32]) -> Result<String, SpeechError> {
        let Some((language, _)) = self.language_id.detect(samples, &self.recognizer.langs()) else {
            return Ok(String::new());
        };
        let mut transcription = Transcription::new(&self.recognizer, &language, DEFAULT_BEAM)
            .map_err(|err| SpeechError::transcription(format!("Transcription failed: {err}")))?;
        transcription.set_context_phrases(&TRAINING_TERMS, DEFAULT_CONTEXT_SCORE);
        transcription.push(samples);
        transcription.finish();
        let text = join_words(transcription.flatten());
        if text.is_empty() {
            return Err(SpeechError::transcription(
                "Could not understand the recording. Dictation supports English, Spanish, Italian and Portuguese.",
            ));
        }
        Ok(text)
    }
}

#[derive(Default)]
struct Cache {
    engine: Option<(PathBuf, Arc<Engine>)>,
    closed: bool,
}

/// Caches the loaded models. Owned by the speech manager so they are released
/// when the cache is cleared (for example as the app exits).
#[derive(Default)]
pub struct Transcriber {
    cache: StdMutex<Cache>,
}

impl Transcriber {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop the cached models and refuse any later preparation.
    pub fn clear(&self) {
        let mut cache = self.lock_cache();
        cache.closed = true;
        cache.engine = None;
    }

    fn lock_cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Verify and load the models ahead of the next transcription. Safe to call
    /// repeatedly and concurrently with [`Transcriber::transcribe`].
    pub fn warm_up(&self, model_dir: &Path) -> Result<(), SpeechError> {
        self.engine(model_dir).map(drop)
    }

    /// Transcribe 16 kHz mono f32 samples in the language that is spoken.
    pub fn transcribe(&self, model_dir: &Path, samples: &[f32]) -> Result<String, SpeechError> {
        self.engine(model_dir)?.transcribe(samples)
    }

    /// Loading happens under the lock so concurrent callers share one load.
    fn engine(&self, model_dir: &Path) -> Result<Arc<Engine>, SpeechError> {
        let mut cache = self.lock_cache();
        if cache.closed {
            return Err(SpeechError::transcription(
                "Transcription is unavailable while the app is closing.",
            ));
        }
        if let Some((dir, engine)) = &cache.engine
            && dir == model_dir
        {
            return Ok(engine.clone());
        }
        let engine = Arc::new(Engine::load(model_dir)?);
        cache.engine = Some((model_dir.to_path_buf(), engine.clone()));
        Ok(engine)
    }
}

fn join_words(words: impl Iterator<Item = Word>) -> String {
    let mut joined = String::new();
    for word in words {
        if !word.join && !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(&word.text);
    }
    joined
}

/// Run local inference off the async runtime for one recording.
pub async fn transcribe_recording(
    transcriber: Arc<Transcriber>,
    model_dir: PathBuf,
    capture: super::audio::Capture,
) -> Result<String, SpeechError> {
    tokio::task::spawn_blocking(move || {
        let samples = capture.finish()?;
        transcriber.transcribe(&model_dir, &samples)
    })
    .await
    .map_err(|err| SpeechError::transcription(format!("Transcription task failed: {err}")))?
}
