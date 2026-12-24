//! Pure-Rust polyphonic piano synthesizer and audio playback stream for Demo / Auto-Play mode.
//!
//! Plays back transcribed [`NoteEvent`]s so the user can hear how the audio was analyzed
//! while watching the falling notes and virtual keyboard animate in sync.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;

use crate::types::NoteEvent;

/// Extra silence tail after the final note ends so release envelopes finish cleanly.
const RELEASE_TAIL_MS: i64 = 650;
/// Short lead-in before the first note sounds so opening blocks scroll visibly into the hit line.
pub const DEMO_LEAD_IN_MS: i64 = 1400;

/// Compute the initial song timestamp (ms) so the first note arrives shortly after start
/// rather than forcing the user through a long empty intro.
pub fn initial_song_time_ms(notes: &[NoteEvent], lead_in_ms: i64) -> i64 {
    let first_start = notes
        .iter()
        .map(|n| n.start_time_ms as i64)
        .min()
        .unwrap_or(0);
    first_start - lead_in_ms
}

/// Convert MIDI note number (21–108) to fundamental frequency in Hz.
pub fn midi_to_hz(midi: u8) -> f32 {
    440.0 * 2.0_f32.powf((midi as f32 - 69.0) / 12.0)
}

#[derive(Debug, Clone)]
struct PianoVoice {
    freq_hz: f32,
    velocity: f32,
    phase: f32,
    age_s: f32,
    duration_s: f32,
    release_s: f32,
    decay_rate: f32,
}

impl PianoVoice {
    fn new(note: &NoteEvent) -> Self {
        let freq_hz = midi_to_hz(note.pitch);
        let duration_ms = note.end_time_ms.saturating_sub(note.start_time_ms).max(110);
        // Higher piano strings decay faster than bass strings (acoustic piano scaling).
        let pitch_norm = ((note.pitch as f32 - 21.0) / 87.0).clamp(0.0, 1.0);
        let decay_rate = 0.85 + pitch_norm * 2.8;
        Self {
            freq_hz,
            velocity: note.velocity.clamp(0.25, 1.0),
            phase: 0.0,
            age_s: 0.0,
            duration_s: duration_ms as f32 / 1000.0,
            release_s: 0.24,
            decay_rate,
        }
    }

    fn is_finished(&self) -> bool {
        self.age_s >= self.duration_s + self.release_s
    }

    /// Render one mono sample with warm acoustic-piano harmonic decay and crisp hammer attack.
    fn next_sample(&mut self, dt: f32, nyquist: f32) -> f32 {
        let t = self.age_s;
        self.age_s += dt;

        // Crisp 3.5ms hammer attack + natural string decay + smooth pedal-like damper release.
        let attack = (t / 0.0035).min(1.0);
        let sustain_decay = (-self.decay_rate * t).exp();
        let release = if t > self.duration_s {
            let r = (1.0 - (t - self.duration_s) / self.release_s).clamp(0.0, 1.0);
            r * r
        } else {
            1.0
        };
        let env = attack * sustain_decay * release * self.velocity;
        if env <= 1e-5 {
            self.phase = (self.phase + TAU * self.freq_hz * dt) % TAU;
            return 0.0;
        }

        // Acoustic piano harmonic profile: brighter harmonics decay faster, scaled by velocity.
        let p = self.phase;
        let bright = 0.55 + 0.45 * self.velocity;
        let mut sig = p.sin();
        if self.freq_hz * 2.0 < nyquist {
            sig += 0.45 * bright * (2.0 * p).sin() * (-1.8 * t).exp();
        }
        if self.freq_hz * 3.0 < nyquist {
            sig += 0.22 * bright * (3.0 * p).sin() * (-3.4 * t).exp();
        }
        if self.freq_hz * 4.0 < nyquist {
            sig += 0.11 * bright * (4.0 * p).sin() * (-5.5 * t).exp();
        }
        if self.freq_hz * 5.0 < nyquist {
            sig += 0.05 * bright * (5.0 * p).sin() * (-8.5 * t).exp();
        }

        self.phase = (self.phase + TAU * self.freq_hz * dt) % TAU;
        sig * env * 0.22
    }
}

/// Pure-Rust polyphonic note sequencer + piano synthesizer.
pub struct SongSynth {
    notes: Vec<NoteEvent>,
    next_note_idx: usize,
    voices: Vec<PianoVoice>,
    sample_rate: u32,
    current_sample: i64,
    end_sample: i64,
}

impl SongSynth {
    pub fn new(mut notes: Vec<NoteEvent>, sample_rate: u32, lead_in_ms: i64) -> Self {
        notes.sort_by_key(|n| (n.start_time_ms, n.pitch));

        let start_ms = initial_song_time_ms(&notes, lead_in_ms);
        let last_end_ms = notes
            .iter()
            .map(|n| n.end_time_ms.max(n.start_time_ms + 120) as i64)
            .max()
            .unwrap_or(0)
            + RELEASE_TAIL_MS;

        let sr = sample_rate.max(8_000) as i64;
        let current_sample = (start_ms * sr) / 1000;
        let end_sample = (last_end_ms * sr) / 1000;

        Self {
            notes,
            next_note_idx: 0,
            voices: Vec::new(),
            sample_rate: sample_rate.max(8_000),
            current_sample,
            end_sample,
        }
    }

    pub fn song_time_ms(&self) -> i64 {
        (self.current_sample * 1000) / self.sample_rate as i64
    }

    pub fn is_finished(&self) -> bool {
        self.current_sample >= self.end_sample && self.voices.is_empty()
    }

    /// Fill `out` with mono `f32` samples in `[-1.0, 1.0]`. Returns `true` once song finishes.
    pub fn render_samples(&mut self, out: &mut [f32]) -> bool {
        let sr = self.sample_rate as f32;
        let dt = 1.0 / sr;
        let nyquist = sr * 0.48;

        for sample in out.iter_mut() {
            let now_ms = self.song_time_ms();

            while self.next_note_idx < self.notes.len()
                && (self.notes[self.next_note_idx].start_time_ms as i64) <= now_ms
            {
                self.voices.push(PianoVoice::new(&self.notes[self.next_note_idx]));
                self.next_note_idx += 1;
            }

            let mut mix = 0.0_f32;
            for voice in &mut self.voices {
                mix += voice.next_sample(dt, nyquist);
            }

            // Soft tanh limiter prevents clipping on dense chords.
            *sample = mix.tanh();
            self.current_sample += 1;
        }

        self.voices.retain(|v| !v.is_finished());
        self.is_finished()
    }
}

/// Active demo playback session. Dropping this struct cleanly stops audio output immediately.
pub struct DemoPlaybackSession {
    #[allow(dead_code)]
    backend: PlaybackBackendHandle,
    song_time_ms: Arc<AtomicI64>,
    finished: Arc<AtomicBool>,
}

impl DemoPlaybackSession {
    /// Start synthesizing and playing `notes` through the default audio output device.
    pub fn start(
        notes: Vec<NoteEvent>,
        lead_in_ms: i64,
        wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self> {
        let initial_ms = initial_song_time_ms(&notes, lead_in_ms);
        let song_time_ms = Arc::new(AtomicI64::new(initial_ms));
        let finished = Arc::new(AtomicBool::new(false));

        let backend = start_playback_backend(
            notes,
            lead_in_ms,
            Arc::clone(&song_time_ms),
            Arc::clone(&finished),
            wake_ui,
        )?;

        Ok(Self {
            backend,
            song_time_ms,
            finished,
        })
    }

    /// Current playback position in song milliseconds (synced to audio output clock).
    pub fn song_time_ms(&self) -> i64 {
        self.song_time_ms.load(Ordering::Relaxed)
    }

    /// True once all transcribed notes and their release tails have finished playing.
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }
}

// ============================================================================
// Linux default backend: pure-Rust PulseAudio / PipeWire-Pulse playback stream
// ============================================================================
#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
struct PlaybackBackendHandle {
    stream: pulseaudio::PlaybackStream,
    _client: pulseaudio::Client,
}

#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
impl Drop for PlaybackBackendHandle {
    fn drop(&mut self) {
        let _ = futures_executor::block_on(self.stream.cork());
        let _ = futures_executor::block_on(self.stream.flush());
        let _ = futures_executor::block_on(self.stream.clone().delete());
    }
}

#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
fn start_playback_backend(
    notes: Vec<NoteEvent>,
    lead_in_ms: i64,
    song_time_ms: Arc<AtomicI64>,
    finished: Arc<AtomicBool>,
    wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Result<PlaybackBackendHandle> {
    use anyhow::Context;
    use futures_executor::block_on;
    use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
    use pulseaudio::protocol::{
        ChannelMap, ChannelPosition, ChannelVolume, PlaybackStreamParams, Prop, Props,
        SampleFormat, SampleSpec,
    };
    use pulseaudio::AsPlaybackSource;
    use std::ffi::CString;

    let app_name = CString::new("piano-trainer-demo").expect("static CString");
    let client = pulseaudio::Client::from_env(app_name)
        .context("Audio output unavailable: could not connect to PulseAudio/PipeWire server")?;

    let server_info = block_on(client.server_info())
        .context("Audio output unavailable: failed to query audio server info")?;
    let sample_rate = if server_info.sample_spec.sample_rate > 0 {
        server_info.sample_spec.sample_rate
    } else {
        48_000
    };

    // ~30ms playback target buffer so highway visual sync stays tight.
    let target_bytes = ((sample_rate as usize / 33).max(512) * std::mem::size_of::<f32>()) as u32;

    let mut props = Props::new();
    props.set(
        Prop::ApplicationName,
        CString::new("Local Piano Trainer").unwrap(),
    );
    props.set(Prop::MediaName, CString::new("Demo Synth Playback").unwrap());

    let params = PlaybackStreamParams {
        sample_spec: SampleSpec {
            format: SampleFormat::Float32Le,
            channels: 1,
            sample_rate,
        },
        channel_map: ChannelMap::new([ChannelPosition::Mono]),
        sink_index: None,
        sink_name: server_info.default_sink_name,
        buffer_attr: BufferAttr {
            max_length: target_bytes * 4,
            target_length: target_bytes,
            pre_buffering: target_bytes,
            minimum_request_length: target_bytes / 2,
            fragment_size: u32::MAX,
        },
        flags: StreamFlags {
            adjust_latency: true,
            ..Default::default()
        },
        cvolume: Some(ChannelVolume::norm(1)),
        props,
        ..Default::default()
    };

    let synth = Arc::new(Mutex::new(SongSynth::new(notes, sample_rate, lead_in_ms)));
    let callback = move |buf: &mut [u8]| -> usize {
        if finished.load(Ordering::Relaxed) {
            buf.fill(0);
            return 0;
        }

        let n_samples = buf.len() / 4;
        if n_samples == 0 {
            return 0;
        }
        let mut mono = vec![0.0_f32; n_samples];
        let done = if let Ok(mut s) = synth.lock() {
            let done = s.render_samples(&mut mono);
            song_time_ms.store(s.song_time_ms(), Ordering::Relaxed);
            done
        } else {
            true
        };

        for (dst, &sample) in buf.chunks_exact_mut(4).zip(mono.iter()) {
            dst.copy_from_slice(&sample.to_le_bytes());
        }

        if done {
            finished.store(true, Ordering::Relaxed);
        }
        if let Some(wake) = &wake_ui {
            wake();
        }
        n_samples * 4
    };

    let stream = block_on(client.create_playback_stream(params, callback.as_playback_source()))
        .context("Audio output unavailable: failed to open playback stream")?;

    Ok(PlaybackBackendHandle {
        stream,
        _client: client,
    })
}

// ============================================================================
// Cross-platform cpal output backend (Windows/macOS, or Linux with --features cpal-alsa)
// ============================================================================
#[cfg(any(not(target_os = "linux"), feature = "cpal-alsa"))]
struct PlaybackBackendHandle {
    _stream: cpal::Stream,
}

#[cfg(any(not(target_os = "linux"), feature = "cpal-alsa"))]
fn start_playback_backend(
    notes: Vec<NoteEvent>,
    lead_in_ms: i64,
    song_time_ms: Arc<AtomicI64>,
    finished: Arc<AtomicBool>,
    wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Result<PlaybackBackendHandle> {
    use anyhow::Context;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .context("Audio output unavailable: no default output device found")?;
    let supported = device
        .default_output_config()
        .context("Audio output unavailable: failed to query default output config")?;

    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let synth = Arc::new(Mutex::new(SongSynth::new(notes, sample_rate, lead_in_ms)));
    let stream_config: cpal::StreamConfig = supported.clone().into();
    let err_fn = |err| {
        eprintln!("Demo playback stream error: {err}");
    };

    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            let synth_c = Arc::clone(&synth);
            let time_c = Arc::clone(&song_time_ms);
            let fin_c = Arc::clone(&finished);
            let wake_c = wake_ui.clone();
            device.build_output_stream(
                &stream_config,
                move |data: &mut [f32], _| {
                    let frames = data.len() / channels.max(1);
                    let mut mono = vec![0.0_f32; frames];
                    if !fin_c.load(Ordering::Relaxed) {
                        if let Ok(mut s) = synth_c.lock() {
                            let done = s.render_samples(&mut mono);
                            time_c.store(s.song_time_ms(), Ordering::Relaxed);
                            if done {
                                fin_c.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                    for (frame, &m) in data.chunks_exact_mut(channels.max(1)).zip(mono.iter()) {
                        frame.fill(m);
                    }
                    if let Some(wake) = &wake_c {
                        wake();
                    }
                },
                err_fn,
                None,
            )?
        }
        cpal::SampleFormat::I16 => {
            let synth_c = Arc::clone(&synth);
            let time_c = Arc::clone(&song_time_ms);
            let fin_c = Arc::clone(&finished);
            let wake_c = wake_ui.clone();
            device.build_output_stream(
                &stream_config,
                move |data: &mut [i16], _| {
                    let frames = data.len() / channels.max(1);
                    let mut mono = vec![0.0_f32; frames];
                    if !fin_c.load(Ordering::Relaxed) {
                        if let Ok(mut s) = synth_c.lock() {
                            let done = s.render_samples(&mut mono);
                            time_c.store(s.song_time_ms(), Ordering::Relaxed);
                            if done {
                                fin_c.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                    for (frame, &m) in data.chunks_exact_mut(channels.max(1)).zip(mono.iter()) {
                        frame.fill((m.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
                    }
                    if let Some(wake) = &wake_c {
                        wake();
                    }
                },
                err_fn,
                None,
            )?
        }
        other => anyhow::bail!("Unsupported output sample format: {other:?}"),
    };

    stream
        .play()
        .context("Audio output unavailable: failed to start output stream")?;
    Ok(PlaybackBackendHandle { _stream: stream })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::detector::{PitchDetectorConfig, RealtimePitchDetector};
    use std::time::Duration;

    #[test]
    fn song_synth_renders_correct_pitch_and_finishes_cleanly() {
        let notes = vec![NoteEvent {
            pitch: 69, // A4 (440 Hz)
            start_time_ms: 100,
            end_time_ms: 450,
            velocity: 0.9,
        }];
        let sr = 48_000u32;
        let mut synth = SongSynth::new(notes, sr, 100);
        assert_eq!(synth.song_time_ms(), 0);

        // First 80ms before note onset -> silence.
        let mut lead_buf = vec![0.0_f32; (sr as usize * 80) / 1000];
        assert!(!synth.render_samples(&mut lead_buf));
        assert!(lead_buf.iter().all(|&s| s == 0.0));

        // Advance into the active note and capture a pitch-detection window.
        let mut skip = vec![0.0_f32; (sr as usize * 40) / 1000];
        synth.render_samples(&mut skip);
        let mut note_buf = vec![0.0_f32; 4096];
        synth.render_samples(&mut note_buf);

        let peak = note_buf.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.05 && peak <= 1.0, "peak={peak}");

        let mut det = RealtimePitchDetector::new(PitchDetectorConfig {
            sample_rate: sr,
            ..Default::default()
        });
        let detected = det
            .detect_window(&note_buf, 150)
            .expect("synth note should be clearly pitched");
        assert_eq!(detected.pitch, 69);

        // Drain rest of song + release tail until finished.
        let mut drain = vec![0.0_f32; 4096];
        let mut finished = false;
        for _ in 0..30 {
            if synth.render_samples(&mut drain) {
                finished = true;
                break;
            }
        }
        assert!(finished);
    }

    #[test]
    fn demo_playback_session_starts_and_stops_without_panic() {
        let notes = vec![NoteEvent {
            pitch: 60,
            start_time_ms: 0,
            end_time_ms: 200,
            velocity: 0.5,
        }];
        match DemoPlaybackSession::start(notes, 100, None) {
            Ok(session) => {
                std::thread::sleep(Duration::from_millis(30));
                drop(session);
            }
            Err(err) => {
                assert!(!err.to_string().is_empty());
            }
        }
    }
}
