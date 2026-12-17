use std::path::PathBuf;

use openpeaks_coach_mac::speech::transcribe::transcribe_samples;

#[test]
#[ignore = "requires OPENPEAKS_WHISPER_MODEL and OPENPEAKS_WHISPER_SAMPLE pointing at the pinned model and jfk.wav"]
fn transcribes_jfk_sample_with_production_transcription() {
    let model_path = PathBuf::from(
        std::env::var("OPENPEAKS_WHISPER_MODEL")
            .expect("OPENPEAKS_WHISPER_MODEL must point at ggml-small.bin"),
    );
    let sample_path = PathBuf::from(
        std::env::var("OPENPEAKS_WHISPER_SAMPLE")
            .expect("OPENPEAKS_WHISPER_SAMPLE must point at jfk.wav"),
    );

    let mut reader = hound::WavReader::open(&sample_path).expect("open jfk.wav");
    let spec = reader.spec();
    assert_eq!(spec.channels, 1, "jfk.wav must be mono");
    assert_eq!(spec.sample_rate, 16_000, "jfk.wav must be 16 kHz");
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .map(|sample| sample.expect("decode f32 sample"))
            .collect(),
        hound::SampleFormat::Int => {
            assert_eq!(spec.bits_per_sample, 16, "jfk.wav must be 16-bit PCM");
            reader
                .samples::<i16>()
                .map(|sample| sample.expect("decode i16 sample") as f32 / 32_768.0)
                .collect()
        }
    };
    assert!(!samples.is_empty(), "sample must contain audio");

    let text = transcribe_samples(&model_path, &samples).expect("local Whisper transcription");
    eprintln!("Whisper transcript: {text}");
    let normalized = normalize_transcript(&text);

    assert!(
        normalized.contains("ask not what your country can do for you"),
        "unexpected transcript: {text}"
    );
    assert!(
        normalized.contains("ask what you can do for your country"),
        "unexpected transcript: {text}"
    );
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
