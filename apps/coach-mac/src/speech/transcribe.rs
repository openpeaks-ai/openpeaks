use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use super::SpeechError;
use super::model::{MODEL_SHA256, MODEL_SIZE, validate_model_file};

const MAX_WORKER_THREADS: usize = 8;

struct CachedContext {
    model_path: PathBuf,
    context: Arc<WhisperContext>,
}

/// Caches one Whisper context while creating a fresh state for every recording.
///
/// Owned by the speech manager so the loaded model is released when the cache
/// is cleared (for example as the app exits).
pub struct Transcriber {
    cache: StdMutex<Option<CachedContext>>,
}

impl Default for Transcriber {
    fn default() -> Self {
        Self::new()
    }
}

impl Transcriber {
    pub fn new() -> Self {
        Self {
            cache: StdMutex::new(None),
        }
    }

    /// Drop the cached context, releasing the model and its GPU resources.
    pub fn clear(&self) {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = None;
    }

    fn cached_context(&self, model_path: &Path) -> Option<Arc<WhisperContext>> {
        let cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache
            .as_ref()
            .and_then(|entry| (entry.model_path == model_path).then(|| entry.context.clone()))
    }

    fn context_for(&self, model_path: &Path) -> Result<Arc<WhisperContext>, SpeechError> {
        if let Some(context) = self.cached_context(model_path) {
            return Ok(context);
        }

        validate_model_file(model_path, MODEL_SIZE, MODEL_SHA256)?;
        let context = WhisperContext::new_with_params(model_path, WhisperContextParameters::new())
            .map_err(|err| {
                SpeechError::transcription(format!("Could not load the Whisper model: {err}"))
            })?;
        let context = Arc::new(context);
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = Some(CachedContext {
            model_path: model_path.to_path_buf(),
            context: context.clone(),
        });
        Ok(context)
    }

    /// Transcribe 16 kHz mono f32 samples with a fresh Whisper state per call.
    ///
    /// The model file's size and SHA-256 are validated before a context is
    /// loaded; later calls reuse the cached context.
    pub fn transcribe(&self, model_path: &Path, samples: &[f32]) -> Result<String, SpeechError> {
        let context = self.context_for(model_path)?;
        let mut state = context.create_state().map_err(|err| {
            SpeechError::transcription(format!("Could not create the Whisper state: {err}"))
        })?;
        transcribe_with_state(&mut state, samples)
    }
}

fn worker_threads() -> i32 {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .clamp(1, MAX_WORKER_THREADS) as i32
}

fn decode_params() -> FullParams<'static, 'static> {
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_n_threads(worker_threads());
    params.set_language(None);
    params.set_translate(false);
    params.set_no_context(true);
    params.set_no_timestamps(true);
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_print_special(false);
    params
}

fn transcribe_with_state(state: &mut WhisperState, samples: &[f32]) -> Result<String, SpeechError> {
    state.full(decode_params(), samples).map_err(|err| {
        SpeechError::transcription(format!("Whisper transcription failed: {err}"))
    })?;

    let mut segments = Vec::new();
    for segment in state.as_iter() {
        let text = segment.to_str_lossy().map_err(|err| {
            SpeechError::transcription(format!(
                "Could not read a Whisper transcription segment: {err}"
            ))
        })?;
        segments.push(text.into_owned());
    }
    Ok(join_segments(segments.iter().map(String::as_str)))
}

fn join_segments<'a>(segments: impl Iterator<Item = &'a str>) -> String {
    let mut joined = String::new();
    for segment in segments {
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(trimmed);
    }
    joined
}

/// Transcribe 16 kHz mono f32 samples locally with the pinned Whisper model.
///
/// This creates a transcriber for the call and drops the loaded context before
/// returning. The app manager keeps a long-lived [`Transcriber`] for repeated
/// recordings.
pub fn transcribe_samples(model_path: &Path, samples: &[f32]) -> Result<String, SpeechError> {
    Transcriber::new().transcribe(model_path, samples)
}

/// Run local inference off the async runtime for one recording.
pub async fn transcribe_recording(
    transcriber: Arc<Transcriber>,
    model_path: PathBuf,
    samples: Vec<f32>,
) -> Result<String, SpeechError> {
    if samples.is_empty() {
        return Ok(String::new());
    }
    tokio::task::spawn_blocking(move || transcriber.transcribe(&model_path, &samples))
        .await
        .map_err(|err| {
            SpeechError::transcription(format!("Whisper transcription task failed: {err}"))
        })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_trimmed_segments_with_single_spaces() {
        let joined =
            join_segments(["  First segment  ", "", "   ", "\nSecond segment\n"].into_iter());
        assert_eq!(joined, "First segment Second segment");
    }

    #[test]
    fn joining_no_content_yields_empty_transcript() {
        assert_eq!(join_segments(std::iter::empty()), "");
        assert_eq!(join_segments([" ", "\n", "\t"].into_iter()), "");
    }
}
