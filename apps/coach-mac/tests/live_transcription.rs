use std::path::PathBuf;
use std::time::Instant;

use openpeaks_coach_mac::speech::transcribe::Transcriber;

const SAMPLE_RATE: usize = 16_000;

fn required_env(name: &str, what: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must point at {what}"))
}

fn model_dir() -> PathBuf {
    PathBuf::from(required_env(
        "OPENPEAKS_SPEECH_MODEL",
        "the directory with the pinned model files",
    ))
}

fn load_wav(path: &str) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path).expect("open wav");
    let spec = reader.spec();
    assert_eq!(spec.channels, 1, "{path} must be mono");
    assert_eq!(spec.sample_rate, 16_000, "{path} must be 16 kHz");
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .map(|sample| sample.expect("decode f32 sample"))
            .collect(),
        hound::SampleFormat::Int => {
            assert_eq!(spec.bits_per_sample, 16, "{path} must be 16-bit PCM");
            reader
                .samples::<i16>()
                .map(|sample| sample.expect("decode i16 sample") as f32 / 32_768.0)
                .collect()
        }
    };
    assert!(!samples.is_empty(), "sample must contain audio");
    samples
}

fn load_jfk() -> Vec<f32> {
    load_wav(&required_env("OPENPEAKS_SPEECH_SAMPLE", "jfk.wav"))
}

fn assert_jfk_transcript(text: &str) {
    let normalized = normalize_transcript(text);
    assert!(
        normalized.contains("ask not what your country can do for you"),
        "unexpected transcript: {text}"
    );
    assert!(
        normalized.contains("ask what you can do for your country"),
        "unexpected transcript: {text}"
    );
}

fn load_non_english() -> Vec<f32> {
    let samples = load_wav(&required_env(
        "OPENPEAKS_SPEECH_NON_ENGLISH_SAMPLE",
        "an over-30-second non-English 16 kHz mono WAV",
    ));
    assert!(
        samples.len() > 30 * SAMPLE_RATE,
        "non-English sample must be longer than 30 seconds"
    );
    samples
}

#[test]
#[ignore = "requires OPENPEAKS_SPEECH_MODEL and OPENPEAKS_SPEECH_SAMPLE pointing at the pinned model files and jfk.wav"]
fn transcribes_jfk_sample_with_production_transcription() {
    let samples = load_jfk();

    let text = Transcriber::new()
        .transcribe(&model_dir(), &samples)
        .expect("local transcription");
    eprintln!("transcript: {text}");
    assert_jfk_transcript(&text);
}

#[test]
#[ignore = "benchmark: requires OPENPEAKS_SPEECH_MODEL and OPENPEAKS_SPEECH_SAMPLE"]
fn reports_cold_and_warm_transcription_latency() {
    let model_dir = model_dir();
    let samples = load_jfk();
    let transcriber = Transcriber::new();

    let started = Instant::now();
    let text = transcriber
        .transcribe(&model_dir, &samples)
        .expect("cold transcription");
    let cold = started.elapsed();
    assert_jfk_transcript(&text);
    eprintln!("cold_ms={}", cold.as_millis());

    for _ in 0..3 {
        let started = Instant::now();
        let text = transcriber
            .transcribe(&model_dir, &samples)
            .expect("warm transcription");
        let warm = started.elapsed();
        assert_jfk_transcript(&text);
        eprintln!("warm_ms={}", warm.as_millis());
    }

    // Preparation happens during recording in the app, so it is outside the timer.
    for _ in 0..3 {
        transcriber.warm_up(&model_dir).expect("warm up");
        let started = Instant::now();
        let text = transcriber
            .transcribe(&model_dir, &samples)
            .expect("prewarmed transcription");
        let prewarmed = started.elapsed();
        assert_jfk_transcript(&text);
        eprintln!("prewarmed_ms={}", prewarmed.as_millis());
    }
}

#[test]
#[ignore = "requires OPENPEAKS_SPEECH_MODEL, OPENPEAKS_SPEECH_SAMPLE, OPENPEAKS_SPEECH_NON_ENGLISH_SAMPLE and OPENPEAKS_SPEECH_NON_ENGLISH_EXPECTED"]
fn transcribes_non_english_sample_between_english_recordings() {
    let model_dir = model_dir();
    let jfk = load_jfk();
    let non_english = load_non_english();
    let expected = normalize_transcript(&required_env(
        "OPENPEAKS_SPEECH_NON_ENGLISH_EXPECTED",
        "a distinctive phrase spoken in the non-English sample",
    ));
    let transcriber = Transcriber::new();

    let first = transcriber
        .transcribe(&model_dir, &jfk)
        .expect("first English transcription");
    assert_jfk_transcript(&first);

    let foreign = transcriber
        .transcribe(&model_dir, &non_english)
        .expect("non-English transcription");
    eprintln!("non-English transcript length: {}", foreign.len());
    assert!(
        normalize_transcript(&foreign).contains(&expected),
        "non-English transcript missed the expected phrase: {foreign}"
    );

    let second = transcriber
        .transcribe(&model_dir, &jfk)
        .expect("second English transcription");
    assert_jfk_transcript(&second);
}

#[test]
#[ignore = "requires OPENPEAKS_SPEECH_MODEL"]
fn silence_yields_an_empty_transcript() {
    let transcriber = Transcriber::new();
    for samples in [&[][..], &[0.0; 160], &vec![0.0; 5 * SAMPLE_RATE]] {
        let text = transcriber
            .transcribe(&model_dir(), samples)
            .expect("silent transcription");
        assert_eq!(text, "", "{} silent samples", samples.len());
    }
}

#[test]
#[ignore = "benchmark: requires OPENPEAKS_SPEECH_MODEL and OPENPEAKS_SPEECH_NON_ENGLISH_SAMPLE"]
fn reports_latency_by_recording_length() {
    let model_dir = model_dir();
    let samples = load_non_english();
    let transcriber = Transcriber::new();

    for seconds in [2usize, 5, 11, 20, 29, 30] {
        let prefix = &samples[..seconds * SAMPLE_RATE];
        let started = Instant::now();
        transcriber
            .transcribe(&model_dir, prefix)
            .expect("prefix transcription");
        eprintln!(
            "seconds={seconds} elapsed_ms={}",
            started.elapsed().as_millis()
        );
    }
}

fn normalize_transcript(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut pending_space = false;
    for character in text.to_lowercase().chars() {
        if character.is_alphanumeric() {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            normalized.push(character);
            pending_space = false;
        } else {
            pending_space = true;
        }
    }
    normalized
}
