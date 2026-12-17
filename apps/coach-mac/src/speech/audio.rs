use std::sync::{Arc, Mutex as StdMutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use objc2::runtime::Bool;
use objc2_av_foundation::{AVCaptureDevice, AVMediaTypeAudio};

use super::SpeechError;

pub const WHISPER_SAMPLE_RATE: u32 = 16_000;

pub fn i16_to_f32(sample: i16) -> f32 {
    f32::from(sample) / 32_768.0
}

pub fn u16_to_f32(sample: u16) -> f32 {
    (f32::from(sample) - 32_768.0) / 32_768.0
}

/// Average interleaved channels into mono frames.
pub fn downmix_to_mono(samples: &[f32], channels: u16) -> Vec<f32> {
    let channel_count = usize::from(channels);
    if channel_count == 0 {
        return Vec::new();
    }
    if channel_count == 1 {
        return samples.to_vec();
    }
    samples
        .chunks_exact(channel_count)
        .map(|frame| frame.iter().sum::<f32>() / channel_count as f32)
        .collect()
}

/// Linearly resample mono samples to `output_rate`.
pub fn resample_linear(samples: &[f32], input_rate: u32, output_rate: u32) -> Vec<f32> {
    if samples.is_empty() || input_rate == 0 || output_rate == 0 {
        return Vec::new();
    }
    if input_rate == output_rate {
        return samples.to_vec();
    }
    let output_len =
        ((samples.len() as u128 * output_rate as u128).div_ceil(input_rate as u128)) as usize;
    if output_len == 0 {
        return Vec::new();
    }
    let last_index = samples.len() - 1;
    let step = input_rate as f64 / output_rate as f64;
    let mut output = Vec::with_capacity(output_len);
    for index in 0..output_len {
        let position = index as f64 * step;
        let left = position.floor() as usize;
        if left >= last_index {
            output.push(samples[last_index]);
        } else {
            let fraction = (position - left as f64) as f32;
            let first = samples[left];
            let second = samples[left + 1];
            output.push(first + (second - first) * fraction);
        }
    }
    output
}

/// Downmix and resample captured audio to 16 kHz mono f32 for Whisper.
pub fn prepare_samples(
    samples: &[f32],
    channels: u16,
    sample_rate: u32,
) -> Result<Vec<f32>, SpeechError> {
    let mono = downmix_to_mono(samples, channels);
    if mono.is_empty() {
        return Err(SpeechError::empty_audio());
    }
    let prepared = resample_linear(&mono, sample_rate, WHISPER_SAMPLE_RATE);
    if prepared.is_empty() {
        return Err(SpeechError::empty_audio());
    }
    Ok(prepared)
}

/// Request microphone access through AVFoundation, prompting only when undetermined.
pub async fn request_microphone_access() -> Result<bool, SpeechError> {
    let media_type = unsafe { AVMediaTypeAudio }.ok_or_else(|| {
        SpeechError::microphone_unavailable("The audio media type is unavailable on this Mac.")
    })?;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    {
        let sender = StdMutex::new(Some(sender));
        let completion = block2::RcBlock::new(move |granted: Bool| {
            let sender = sender
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(sender) = sender {
                let _ = sender.send(granted.as_bool());
            }
        });
        unsafe {
            AVCaptureDevice::requestAccessForMediaType_completionHandler(media_type, &completion);
        }
    }
    receiver.await.map_err(|_| {
        SpeechError::microphone_unavailable("The microphone permission request did not complete.")
    })
}

/// One in-memory capture session. Dropping the capture discards buffered audio.
pub struct Capture {
    stream: cpal::Stream,
    buffer: Arc<StdMutex<Vec<f32>>>,
    channels: u16,
    sample_rate: u32,
    stream_error: Arc<StdMutex<Option<String>>>,
}

impl Capture {
    pub fn start() -> Result<Self, SpeechError> {
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or_else(|| {
            SpeechError::microphone_unavailable("No microphone input device is available.")
        })?;
        let supported = device.default_input_config().map_err(|err| {
            SpeechError::microphone_unavailable(format!(
                "Could not query the default microphone: {err}"
            ))
        })?;
        let sample_format = supported.sample_format();
        let config = supported.config();
        let channels = config.channels;
        let sample_rate = config.sample_rate;
        let buffer = Arc::new(StdMutex::new(Vec::<f32>::new()));
        let stream_error = Arc::new(StdMutex::new(None::<String>));

        let stream = match sample_format {
            cpal::SampleFormat::F32 => build_input_stream(
                &device,
                config,
                buffer.clone(),
                stream_error.clone(),
                |sample: f32| sample,
            ),
            cpal::SampleFormat::I16 => build_input_stream(
                &device,
                config,
                buffer.clone(),
                stream_error.clone(),
                i16_to_f32,
            ),
            cpal::SampleFormat::U16 => build_input_stream(
                &device,
                config,
                buffer.clone(),
                stream_error.clone(),
                u16_to_f32,
            ),
            other => {
                return Err(SpeechError::unsupported_format(format!(
                    "Unsupported microphone sample format: {other}"
                )));
            }
        }?;

        stream.play().map_err(|err| {
            SpeechError::stream(format!("Could not start the microphone stream: {err}"))
        })?;

        Ok(Self {
            stream,
            buffer,
            channels,
            sample_rate,
            stream_error,
        })
    }

    /// Stop the stream and return 16 kHz mono f32 samples for Whisper.
    pub fn finish(self) -> Result<Vec<f32>, SpeechError> {
        let Self {
            stream,
            buffer,
            channels,
            sample_rate,
            stream_error,
        } = self;
        drop(stream);

        let recorded_error = stream_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(message) = recorded_error {
            return Err(SpeechError::stream(message));
        }

        let samples = {
            let mut guard = buffer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *guard)
        };
        prepare_samples(&samples, channels, sample_rate)
    }
}

fn build_input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    buffer: Arc<StdMutex<Vec<f32>>>,
    stream_error: Arc<StdMutex<Option<String>>>,
    convert: fn(T) -> f32,
) -> Result<cpal::Stream, SpeechError>
where
    T: cpal::SizedSample + Send + 'static,
{
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                let mut guard = buffer
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.extend(data.iter().copied().map(convert));
            },
            move |err| {
                let mut guard = stream_error
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if guard.is_none() {
                    *guard = Some(format!("Microphone stream error: {err}"));
                }
            },
            None,
        )
        .map_err(|err| SpeechError::stream(format!("Could not open the microphone stream: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmixes_stereo_by_averaging_channels() {
        let stereo = [0.5_f32, -0.5, 1.0, 0.0, 0.25, 0.75];
        let mono = downmix_to_mono(&stereo, 2);
        assert_eq!(mono, vec![0.0, 0.5, 0.5]);
    }

    #[test]
    fn downmix_preserves_mono() {
        let mono = [0.1_f32, -0.2, 0.3];
        assert_eq!(downmix_to_mono(&mono, 1), mono);
    }

    #[test]
    fn resamples_48khz_to_16khz_with_constant_signal_preserved() {
        let input = vec![0.25_f32; 48_000];
        let output = resample_linear(&input, 48_000, 16_000);
        assert_eq!(output.len(), 16_000);
        assert!(
            output
                .iter()
                .all(|sample| (*sample - 0.25_f32).abs() < 1e-6)
        );
    }

    #[test]
    fn prepare_samples_downmixes_then_resamples() {
        let mut stereo = Vec::with_capacity(96_000);
        for _ in 0..48_000 {
            stereo.push(0.4_f32);
            stereo.push(0.6_f32);
        }
        let prepared = prepare_samples(&stereo, 2, 48_000).expect("prepared audio");
        assert_eq!(prepared.len(), 16_000);
        assert!(
            prepared
                .iter()
                .all(|sample| (*sample - 0.5_f32).abs() < 1e-6)
        );
    }

    #[test]
    fn normalizes_i16_and_u16_samples() {
        assert_eq!(i16_to_f32(0), 0.0);
        assert_eq!(i16_to_f32(i16::MAX), 32_767.0 / 32_768.0);
        assert_eq!(i16_to_f32(i16::MIN), -1.0);
        assert_eq!(u16_to_f32(32_768), 0.0);
        assert_eq!(u16_to_f32(0), -1.0);
        assert_eq!(u16_to_f32(u16::MAX), 32_767.0 / 32_768.0);
    }
}
