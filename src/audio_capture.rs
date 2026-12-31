//! Microphone recording to a 16 kHz mono 16-bit WAV, the format SwiftUI's dictation records
//! with `AVAudioRecorder` and both transcription providers read.
//!
//! Capture runs on cpal's audio thread at the device's own rate; samples are mixed to mono as
//! they arrive and resampled once when recording stops.

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Sample, SampleFormat, SizedSample};

pub const TARGET_SAMPLE_RATE: u32 = 16_000;

/// A running microphone recording. Dropping it stops capture and discards the audio.
pub struct Recorder {
    stream: cpal::Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    error: Arc<Mutex<Option<String>>>,
    source_rate: u32,
}

/// What [`CapturedAudio::write_wav`] wrote.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordingSummary {
    pub seconds: f32,
    /// Peak absolute level, 0…1.
    pub peak: f32,
}

impl Recorder {
    /// Opens the default input device and starts capturing.
    pub fn start() -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| anyhow!(crate::tr!("No microphone was found.")))?;
        let supported = device
            .default_input_config()
            .map_err(|e| anyhow!(crate::tr!("Could not start microphone recording: %@", e)))?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let channels = usize::from(config.channels.max(1));
        let source_rate = config.sample_rate;
        let samples = Arc::new(Mutex::new(Vec::with_capacity(source_rate as usize * 30)));
        let error = Arc::new(Mutex::new(None));

        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, &config, channels, &samples, &error),
            SampleFormat::I16 => build::<i16>(&device, &config, channels, &samples, &error),
            SampleFormat::I32 => build::<i32>(&device, &config, channels, &samples, &error),
            SampleFormat::U16 => build::<u16>(&device, &config, channels, &samples, &error),
            SampleFormat::I8 => build::<i8>(&device, &config, channels, &samples, &error),
            SampleFormat::U8 => build::<u8>(&device, &config, channels, &samples, &error),
            SampleFormat::F64 => build::<f64>(&device, &config, channels, &samples, &error),
            other => Err(anyhow!(crate::tr!("The microphone's sample format (%@) isn't supported.", other))),
        }?;
        stream
            .play()
            .map_err(|e| anyhow!(crate::tr!("Could not start microphone recording: %@", e)))?;
        Ok(Self { stream, samples, error, source_rate })
    }

    /// Stops capture. Cheap; the stream must be stopped on the thread that started it.
    pub fn stop(self) -> Result<CapturedAudio> {
        let _ = self.stream.pause();
        drop(self.stream);
        if let Some(message) = self.error.lock().ok().and_then(|mut e| e.take()) {
            return Err(anyhow!(crate::tr!("The microphone stopped: %@", message)));
        }
        let mono = std::mem::take(&mut *self.samples.lock().map_err(|_| anyhow!(crate::tr!("Recording failed.")))?);
        Ok(CapturedAudio { mono, source_rate: self.source_rate })
    }
}

/// Mono audio at the device's rate, ready to be written off the UI thread.
pub struct CapturedAudio {
    mono: Vec<f32>,
    source_rate: u32,
}

impl CapturedAudio {
    /// Writes the recording to `path` as 16 kHz mono 16-bit PCM.
    pub fn write_wav(&self, path: &Path) -> Result<RecordingSummary> {
        let resampled = resample_linear(&self.mono, self.source_rate, TARGET_SAMPLE_RATE);
        let peak = resampled.iter().fold(0f32, |m, s| m.max(s.abs()));
        write_wav(path, &resampled)?;
        Ok(RecordingSummary {
            seconds: resampled.len() as f32 / TARGET_SAMPLE_RATE as f32,
            peak,
        })
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    samples: &Arc<Mutex<Vec<f32>>>,
    error: &Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: cpal::FromSample<T>,
{
    let sink = samples.clone();
    let errors = error.clone();
    device
        .build_input_stream(
            config.clone(),
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                if let Ok(mut out) = sink.try_lock() {
                    mix_to_mono(data, channels, &mut out);
                } else if let Ok(mut out) = sink.lock() {
                    mix_to_mono(data, channels, &mut out);
                }
            },
            move |err| {
                if let Ok(mut slot) = errors.lock() {
                    slot.get_or_insert_with(|| err.to_string());
                }
            },
            None,
        )
        .map_err(|e| anyhow!(crate::tr!("Could not start microphone recording: %@", e)))
}

/// Averages interleaved frames into mono `f32` samples.
pub fn mix_to_mono<T>(interleaved: &[T], channels: usize, out: &mut Vec<f32>)
where
    T: Sample,
    f32: cpal::FromSample<T>,
{
    let channels = channels.max(1);
    out.extend(interleaved.chunks(channels).map(|frame| {
        frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / frame.len() as f32
    }));
}

/// Linear-interpolation resampler. Speech recognisers band-limit internally, so this is enough
/// for dictation.
pub fn resample_linear(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return input.to_vec();
    }
    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    (0..out_len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let index = pos.floor() as usize;
            let frac = (pos - index as f64) as f32;
            let a = input[index.min(input.len() - 1)];
            let b = input[(index + 1).min(input.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

/// Writes mono `f32` samples as a 16 kHz 16-bit PCM WAV.
pub fn write_wav(path: &Path, samples: &[f32]) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for s in samples {
        writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)?;
    }
    writer.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_frames_mix_to_mono() {
        let mut out = Vec::new();
        mix_to_mono(&[1.0f32, 0.0, -0.5, -0.5], 2, &mut out);
        assert_eq!(out, vec![0.5, -0.5]);
        let mut ints = Vec::new();
        mix_to_mono(&[i16::MAX, i16::MAX], 1, &mut ints);
        assert!((ints[0] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn resampling_48k_to_16k_keeps_duration_and_shape() {
        let input: Vec<f32> = (0..48_000).map(|i| i as f32 / 48_000.0).collect();
        let out = resample_linear(&input, 48_000, 16_000);
        assert_eq!(out.len(), 16_000);
        assert!((out[8_000] - 0.5).abs() < 1e-3);
        assert_eq!(resample_linear(&input[..10], 16_000, 16_000).len(), 10);
        assert!(resample_linear(&[], 44_100, 16_000).is_empty());
    }

    #[test]
    fn wav_is_16k_mono_16_bit() {
        let path = std::env::temp_dir().join(format!("apa-capture-{}.wav", std::process::id()));
        write_wav(&path, &[0.0, 0.5, -1.0, 2.0]).unwrap();
        let reader = hound::WavReader::open(&path).unwrap();
        let spec = reader.spec();
        assert_eq!((spec.channels, spec.sample_rate, spec.bits_per_sample), (1, 16_000, 16));
        let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(samples, vec![0, 16_384, -i16::MAX, i16::MAX]);
        let _ = std::fs::remove_file(&path);
    }
}
