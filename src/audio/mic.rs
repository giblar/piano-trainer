//! Real-time microphone capture + pitch detection stream.
//!
//! Architecture:
//! - The audio capture callback pushes raw mono PCM chunks `(Vec<f32>, timestamp_ms)`
//!   into an `mpsc` channel without doing DSP on the audio thread.
//! - A dedicated `"pitch-detector"` worker thread owns [`RealtimePitchDetector`] and
//!   emits [`MicEvent::Note`] events whenever a confident piano-range pitch is detected.
//! - Dropping [`MicSession`] stops the capture stream, closes the PCM channel, and
//!   cleanly shuts down the pitch worker thread.
//!
//! Backends:
//! - Linux (default): pure-Rust native PulseAudio/PipeWire-Pulse client (`pulseaudio` crate).
//! - Windows/macOS (or Linux with `--features cpal-alsa`): `cpal`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::Result;

use crate::pitch::detector::{PitchDetectorConfig, RealtimePitchDetector};
use crate::types::DetectedNote;

/// Events emitted from the active microphone input session.
#[derive(Debug, Clone)]
pub enum MicEvent {
    /// A confident piano-range note was detected from the microphone.
    Note(DetectedNote),
    /// A stream error occurred while listening.
    #[allow(dead_code)]
    Error(String),
}

type PcmChunk = (Vec<f32>, u64);

/// Convert linear PCM RMS (`0.0..=1.0`) to a perceptual `0.0..=1.0` meter level (`-54 dB..0 dB`).
pub fn rms_to_meter_level(rms: f32) -> f32 {
    if !rms.is_finite() || rms <= 1e-5 {
        return 0.0;
    }
    let db = 20.0 * rms.log10();
    ((db + 54.0) / 54.0).clamp(0.0, 1.0)
}

fn chunk_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples
        .iter()
        .map(|&s| if s.is_finite() { s * s } else { 0.0 })
        .sum();
    (sum_sq / samples.len() as f32).sqrt()
}

/// Active microphone capture handle. Dropping this struct cleanly stops and
/// releases the microphone stream and joins the pitch-detection thread.
pub struct MicSession {
    backend: Option<BackendHandle>,
    worker: Option<JoinHandle<()>>,
    sample_rate: u32,
    input_level_bits: Arc<AtomicU32>,
}

impl Drop for MicSession {
    fn drop(&mut self) {
        // Drop the audio stream first so its sender closes and the worker thread exits.
        self.backend.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl MicSession {
    /// Start capturing audio from the default system microphone and emit
    /// [`MicEvent::Note`] whenever a confident piano note is detected.
    ///
    /// Returns a descriptive `Err` (never panics) if no microphone or audio server is available.
    pub fn start(
        mut config: PitchDetectorConfig,
        wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<(Self, mpsc::Receiver<MicEvent>)> {
        let (event_tx, event_rx) = mpsc::channel();
        let (pcm_tx, pcm_rx) = mpsc::channel::<PcmChunk>();

        let (backend, sample_rate) =
            start_backend(&config, pcm_tx, event_tx.clone(), wake_ui.clone())?;
        config.sample_rate = sample_rate;

        let input_level_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let level_writer = Arc::clone(&input_level_bits);

        let worker = thread::Builder::new()
            .name("pitch-detector".to_string())
            .spawn(move || {
                let mut detector = RealtimePitchDetector::new(config);
                let mut smoothed_level = 0.0_f32;
                while let Ok((samples, timestamp_ms)) = pcm_rx.recv() {
                    let raw_level = rms_to_meter_level(chunk_rms(&samples));
                    // Fast attack, smooth decay for responsive DAW-style level metering.
                    smoothed_level = if raw_level > smoothed_level {
                        raw_level
                    } else {
                        smoothed_level * 0.72 + raw_level * 0.28
                    };
                    level_writer.store(smoothed_level.to_bits(), Ordering::Relaxed);

                    let notes = detector.push_samples(&samples, timestamp_ms);
                    let emitted = !notes.is_empty();
                    for note in notes {
                        if event_tx.send(MicEvent::Note(note)).is_err() {
                            return;
                        }
                    }
                    if emitted {
                        if let Some(wake) = &wake_ui {
                            wake();
                        }
                    }
                }
            })?;

        Ok((
            Self {
                backend: Some(backend),
                worker: Some(worker),
                sample_rate,
                input_level_bits,
            },
            event_rx,
        ))
    }

    /// Current smoothed microphone input level in `0.0..=1.0` (`-54 dB..0 dB`).
    pub fn input_level(&self) -> f32 {
        f32::from_bits(self.input_level_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }

    /// Sample rate currently used by the microphone stream.
    #[allow(dead_code)]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Explicitly stop and deactivate the microphone stream.
    #[allow(dead_code)]
    pub fn stop(self) {
        drop(self);
    }
}

// ============================================================================
// Linux default backend: pure-Rust PulseAudio / PipeWire-Pulse native client
// ============================================================================
#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
struct BackendHandle {
    stream: pulseaudio::RecordStream,
    _client: pulseaudio::Client,
}

#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
impl Drop for BackendHandle {
    fn drop(&mut self) {
        let _ = futures_executor::block_on(self.stream.cork());
        let _ = futures_executor::block_on(self.stream.clone().delete());
    }
}

#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
fn start_backend(
    config: &PitchDetectorConfig,
    pcm_tx: mpsc::Sender<PcmChunk>,
    _event_tx: mpsc::Sender<MicEvent>,
    _wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Result<(BackendHandle, u32)> {
    use anyhow::Context;
    use futures_executor::block_on;
    use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
    use pulseaudio::protocol::{
        ChannelMap, ChannelPosition, Prop, Props, RecordStreamParams, SampleFormat, SampleSpec,
    };
    use std::ffi::CString;

    let app_name = CString::new("piano-trainer").expect("static CString");
    let client = pulseaudio::Client::from_env(app_name)
        .context("Microphone unavailable: could not connect to PulseAudio/PipeWire audio server")?;

    let server_info = block_on(client.server_info())
        .context("Microphone unavailable: failed to query audio server info")?;
    let sources = block_on(client.list_sources())
        .context("Microphone unavailable: failed to enumerate input devices")?;

    if sources.is_empty() {
        anyhow::bail!("Microphone unavailable: no audio input devices found");
    }

    let sample_rate = if server_info.sample_spec.sample_rate > 0 {
        server_info.sample_spec.sample_rate
    } else {
        48_000
    };

    // Request ~21ms fragments (1024 mono f32 samples = 4096 bytes) for low latency (<200ms).
    let fragment_bytes = (config.hop_size.max(512) * std::mem::size_of::<f32>()) as u32;

    let mut props = Props::new();
    props.set(
        Prop::ApplicationName,
        CString::new("Local Piano Trainer").unwrap(),
    );
    props.set(Prop::MediaName, CString::new("Microphone Input").unwrap());

    let params = RecordStreamParams {
        sample_spec: SampleSpec {
            format: SampleFormat::Float32Le,
            channels: 1,
            sample_rate,
        },
        channel_map: ChannelMap::new([ChannelPosition::Mono]),
        source_index: None,
        source_name: server_info.default_source_name,
        buffer_attr: BufferAttr {
            max_length: u32::MAX,
            target_length: u32::MAX,
            pre_buffering: u32::MAX,
            minimum_request_length: u32::MAX,
            fragment_size: fragment_bytes,
        },
        flags: StreamFlags {
            adjust_latency: true,
            ..Default::default()
        },
        direct_on_input_index: None,
        cvolume: None,
        props,
        formats: Vec::new(),
    };

    let started_at = Instant::now();

    let stream = block_on(client.create_record_stream(params, move |bytes: &[u8]| {
        let mut samples = Vec::with_capacity(bytes.len() / 4);
        for chunk in bytes.chunks_exact(4) {
            samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        let now_ms = started_at.elapsed().as_millis() as u64;
        let _ = pcm_tx.send((samples, now_ms));
    }))
    .context("Microphone unavailable: failed to open audio capture stream")?;

    Ok((
        BackendHandle {
            stream,
            _client: client,
        },
        sample_rate,
    ))
}

// ============================================================================
// Cross-platform cpal backend (Windows/macOS, or Linux with --features cpal-alsa)
// ============================================================================
#[cfg(any(not(target_os = "linux"), feature = "cpal-alsa"))]
struct BackendHandle {
    _stream: cpal::Stream,
}

#[cfg(any(not(target_os = "linux"), feature = "cpal-alsa"))]
fn start_backend(
    _config: &PitchDetectorConfig,
    pcm_tx: mpsc::Sender<PcmChunk>,
    event_tx: mpsc::Sender<MicEvent>,
    wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Result<(BackendHandle, u32)> {
    use anyhow::Context;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .context("Microphone unavailable: no default input device found")?;

    let supported = device
        .default_input_config()
        .context("Microphone unavailable: failed to query default input config")?;

    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let started_at = Instant::now();

    let err_fn = move |err: cpal::StreamError| {
        let _ = event_tx.send(MicEvent::Error(format!("Microphone stream error: {err}")));
        if let Some(wake) = &wake_ui {
            wake();
        }
    };

    let stream_config: cpal::StreamConfig = supported.clone().into();

    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &stream_config,
            move |data: &[f32], _| {
                let mono = crate::audio::loader::downmix_to_mono(data, channels);
                let _ = pcm_tx.send((mono, started_at.elapsed().as_millis() as u64));
            },
            err_fn,
            None,
        )?,
        cpal::SampleFormat::I16 => device.build_input_stream(
            &stream_config,
            move |data: &[i16], _| {
                let f32_samples: Vec<f32> =
                    data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                let mono = crate::audio::loader::downmix_to_mono(&f32_samples, channels);
                let _ = pcm_tx.send((mono, started_at.elapsed().as_millis() as u64));
            },
            err_fn,
            None,
        )?,
        cpal::SampleFormat::U16 => device.build_input_stream(
            &stream_config,
            move |data: &[u16], _| {
                let f32_samples: Vec<f32> = data
                    .iter()
                    .map(|&s| (s as f32 / u16::MAX as f32) * 2.0 - 1.0)
                    .collect();
                let mono = crate::audio::loader::downmix_to_mono(&f32_samples, channels);
                let _ = pcm_tx.send((mono, started_at.elapsed().as_millis() as u64));
            },
            err_fn,
            None,
        )?,
        other => anyhow::bail!("Unsupported microphone sample format: {other:?}"),
    };

    stream
        .play()
        .context("Microphone unavailable: failed to start input stream")?;

    Ok((BackendHandle { _stream: stream }, sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rms_to_meter_level_maps_silence_mid_and_full_scale() {
        assert_eq!(rms_to_meter_level(0.0), 0.0);
        assert_eq!(rms_to_meter_level(-0.1), 0.0);
        let mid = rms_to_meter_level(0.05);
        assert!(mid > 0.45 && mid < 0.65, "mid={mid}");
        assert!((rms_to_meter_level(1.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn mic_session_handles_start_and_stop_without_panic() {
        // On systems with an active audio server, this verifies live mic open + close.
        // On headless CI systems without an audio server, this verifies graceful Err without panic.
        match MicSession::start(PitchDetectorConfig::default(), None) {
            Ok((session, _rx)) => {
                assert!(session.sample_rate() > 0);
                std::thread::sleep(Duration::from_millis(50));
                session.stop();
            }
            Err(err) => {
                assert!(!err.to_string().is_empty());
            }
        }
    }
}
