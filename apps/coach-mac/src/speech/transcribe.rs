use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use super::SpeechError;
use super::audio::WHISPER_SAMPLE_RATE;
use super::model::{MODEL_SHA256, MODEL_SIZE, validate_model_file};

const MAX_WORKER_THREADS: usize = 8;
const AUDIO_CONTEXT_FRAMES_PER_SECOND: usize = 50;
const AUDIO_CONTEXT_ALIGNMENT: usize = 256;
const MAX_AUDIO_CONTEXT_FRAMES: usize = 1_500;

struct CachedContext {
    model_path: PathBuf,
    context: Arc<WhisperContext>,
}

#[derive(Default)]
struct Cache {
    context: Option<CachedContext>,
    prepared_state: Option<WhisperState>,
    closed: bool,
}

/// Caches one Whisper context plus one single-use prepared state.
///
/// Every transcription consumes a state that was created fresh for it, so
/// decoder RNG and encoder context sizes are never carried between recordings.
/// Owned by the speech manager so the loaded model is released when the cache
/// is cleared (for example as the app exits).
pub struct Transcriber {
    cache: StdMutex<Cache>,
}

impl Default for Transcriber {
    fn default() -> Self {
        Self::new()
    }
}

impl Transcriber {
    pub fn new() -> Self {
        Self {
            cache: StdMutex::new(Cache::default()),
        }
    }

    /// Drop the cached context and prepared state, releasing the model and its
    /// GPU resources, and refuse any later preparation.
    pub fn clear(&self) {
        let mut cache = self.lock_cache();
        cache.closed = true;
        cache.prepared_state = None;
        cache.context = None;
    }

    fn lock_cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Load the model (validating its size and SHA-256) and create the fresh
    /// state the next transcription will consume. Safe to call repeatedly and
    /// concurrently with [`Transcriber::transcribe`].
    pub fn warm_up(&self, model_path: &Path) -> Result<(), SpeechError> {
        prepare_state(&mut self.lock_cache(), model_path)
    }

    /// Transcribe 16 kHz mono f32 samples with a fresh Whisper state per call.
    ///
    /// The model file's size and SHA-256 are validated before a context is
    /// loaded; later calls reuse the cached context and a state prepared ahead
    /// of time by [`Transcriber::warm_up`] when one is available.
    pub fn transcribe(&self, model_path: &Path, samples: &[f32]) -> Result<String, SpeechError> {
        let mut state = {
            let mut cache = self.lock_cache();
            prepare_state(&mut cache, model_path)?;
            cache
                .prepared_state
                .take()
                .expect("prepare_state stores a state on success")
        };
        transcribe_with_state(&mut state, samples)
    }
}

fn create_state(context: &WhisperContext) -> Result<WhisperState, SpeechError> {
    context.create_state().map_err(|err| {
        SpeechError::transcription(format!("Could not create the Whisper state: {err}"))
    })
}

fn prepare_state(cache: &mut Cache, model_path: &Path) -> Result<(), SpeechError> {
    if cache.closed {
        return Err(SpeechError::transcription(
            "Whisper transcription is unavailable while the app is closing.",
        ));
    }

    let cached = cache
        .context
        .as_ref()
        .filter(|entry| entry.model_path == model_path);
    if let Some(entry) = cached {
        if cache.prepared_state.is_none() {
            cache.prepared_state = Some(create_state(&entry.context)?);
        }
        return Ok(());
    }

    validate_model_file(model_path, MODEL_SIZE, MODEL_SHA256)?;
    let context = WhisperContext::new_with_params(model_path, WhisperContextParameters::new())
        .map_err(|err| {
            SpeechError::transcription(format!("Could not load the Whisper model: {err}"))
        })?;
    let state = create_state(&context)?;
    cache.context = Some(CachedContext {
        model_path: model_path.to_path_buf(),
        context: Arc::new(context),
    });
    cache.prepared_state = Some(state);
    Ok(())
}

fn worker_threads() -> i32 {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .clamp(1, MAX_WORKER_THREADS) as i32
}

/// Encoder context frames (20 ms each) needed for `sample_count` samples,
/// aligned to the native K/V padding and capped at the model's 30-second
/// maximum so longer recordings keep the original full context.
fn audio_context_frames(sample_count: usize) -> i32 {
    let samples_per_frame = WHISPER_SAMPLE_RATE as usize / AUDIO_CONTEXT_FRAMES_PER_SECOND;
    let required = sample_count
        .div_ceil(samples_per_frame)
        .clamp(1, MAX_AUDIO_CONTEXT_FRAMES);
    (required.div_ceil(AUDIO_CONTEXT_ALIGNMENT) * AUDIO_CONTEXT_ALIGNMENT)
        .min(MAX_AUDIO_CONTEXT_FRAMES) as i32
}

fn decode_params(sample_count: usize) -> FullParams<'static, 'static> {
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_n_threads(worker_threads());
    params.set_language(None);
    params.set_audio_ctx(audio_context_frames(sample_count));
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
    state
        .full(decode_params(samples.len()), samples)
        .map_err(|err| {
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
/// This creates a transcriber for the call and drops the loaded context and
/// its prepared state before returning. The app manager keeps a long-lived
/// [`Transcriber`] that caches the context and prepares a fresh state per
/// recording.
pub fn transcribe_samples(model_path: &Path, samples: &[f32]) -> Result<String, SpeechError> {
    Transcriber::new().transcribe(model_path, samples)
}

/// Run local inference off the async runtime for one recording.
pub async fn transcribe_recording(
    transcriber: Arc<Transcriber>,
    model_path: PathBuf,
    capture: super::audio::Capture,
) -> Result<String, SpeechError> {
    tokio::task::spawn_blocking(move || {
        let samples = capture.finish()?;
        transcriber.transcribe(&model_path, &samples)
    })
    .await
    .map_err(|err| {
        SpeechError::transcription(format!("Whisper transcription task failed: {err}"))
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_context_is_aligned_and_capped() {
        let rate = WHISPER_SAMPLE_RATE as usize;
        assert_eq!(audio_context_frames(1), 256);
        assert_eq!(audio_context_frames(5 * rate), 256);
        assert_eq!(audio_context_frames(11 * rate), 768);
        assert_eq!(audio_context_frames(25 * rate + rate * 3 / 5), 1_280);
        assert_eq!(audio_context_frames(25 * rate + rate * 3 / 5 + 1), 1_500);
        assert_eq!(audio_context_frames(30 * rate), 1_500);
        assert_eq!(audio_context_frames(31 * rate), 1_500);
    }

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
