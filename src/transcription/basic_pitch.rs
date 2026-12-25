//! Audio-to-note transcription powered by `basic-pitch-rs` with optional HTDemucs
//! AI piano isolation and piano-specific post-processing refinement.

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

use anyhow::{Context, Result};
use basic_pitch::constants::AUDIO_SAMPLE_RATE;
use basic_pitch::model::{Backend, TractBackend};
use basic_pitch::window::window_count;
use basic_pitch::{BasicPitch, NoteParams, Posteriorgrams};

use crate::audio::loader;
use crate::audio::synth;
use crate::transcription::isolate;
use crate::transcription::piano_onnx::{self, PedalEvent, PianoOnnxConfig};
use crate::transcription::refine::{
    piano_note_params, refine_piano_notes, soft_piano_note_params,
};
use crate::types::{AudioData, NoteEvent, PIANO_MAX_MIDI, PIANO_MIN_MIDI};

/// Sample rate expected by Basic Pitch (22,050 Hz).
pub const TARGET_SAMPLE_RATE: u32 = AUDIO_SAMPLE_RATE;

/// Progress and completion events emitted by a background transcription/analysis thread.
#[derive(Debug, Clone)]
pub enum TranscriptionEvent {
    /// Decoded source duration (seconds) reported as soon as audio loads.
    LoadedDuration(f32),
    /// Progress fraction in `0.0..=1.0` with human-readable stage label.
    Progress { fraction: f32, stage: String },
    /// Transcription completed with piano-range notes (sorted by `start_time_ms`) and sustain pedals.
    Finished {
        notes: Vec<NoteEvent>,
        pedals: Vec<PedalEvent>,
    },
    /// Transcription failed with an error message.
    Failed(String),
}

/// Resample mono audio from `from_rate` to `to_rate` using a Hann-windowed sinc filter.
///
/// Preserves absolute signal gain (Basic Pitch depends on absolute amplitude).
pub fn resample_mono(samples: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if samples.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return samples
            .iter()
            .map(|&s| if s.is_finite() { s } else { 0.0 })
            .collect();
    }

    let ratio = to_rate as f64 / from_rate as f64;
    let out_len = ((samples.len() as f64) * ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);

    let cutoff = ratio.min(1.0);
    let half_taps: i64 = if ratio < 1.0 {
        (8.0 / cutoff).ceil() as i64
    } else {
        8
    };
    let half_taps_f = half_taps as f64;
    let pi = std::f64::consts::PI;

    for i in 0..out_len {
        let src_pos = (i as f64) / ratio;
        let center = src_pos.floor() as i64;
        let start = (center - half_taps).max(0);
        let end = (center + half_taps).min(samples.len() as i64 - 1);

        let mut acc = 0.0_f64;
        let mut weight_sum = 0.0_f64;

        for idx in start..=end {
            let x = src_pos - idx as f64;
            if x.abs() >= half_taps_f {
                continue;
            }
            let sinc = if x.abs() < 1e-9 {
                1.0
            } else {
                let px = pi * cutoff * x;
                px.sin() / px
            };
            let window = 0.5 * (1.0 + (pi * x / half_taps_f).cos());
            let w = sinc * window * cutoff;
            let sample = samples[idx as usize];
            if sample.is_finite() {
                acc += sample as f64 * w;
            }
            weight_sum += w;
        }

        let value = if weight_sum.abs() > 1e-9 {
            (acc / weight_sum) as f32
        } else {
            0.0
        };
        out.push(value);
    }

    out
}

/// Filter notes to the 88-key piano range (MIDI 21..=108), sanitize values,
/// and sort by `start_time_ms` ascending (tie-breaking by `pitch` ascending).
#[allow(dead_code)]
pub fn filter_and_sort_notes(notes: Vec<NoteEvent>) -> Vec<NoteEvent> {
    let mut filtered: Vec<NoteEvent> = notes
        .into_iter()
        .filter(|n| (PIANO_MIN_MIDI..=PIANO_MAX_MIDI).contains(&n.pitch))
        .map(|mut n| {
            if n.end_time_ms < n.start_time_ms {
                n.end_time_ms = n.start_time_ms;
            }
            n.velocity = if n.velocity.is_finite() {
                n.velocity.clamp(0.0, 1.0)
            } else {
                0.0
            };
            n
        })
        .collect();

    filtered.sort_by_key(|n| (n.start_time_ms, n.pitch));
    filtered
}

/// Wrapper around a Basic Pitch [`Backend`] that reports window-by-window progress.
struct ProgressBackend<B: Backend> {
    inner: B,
    total_windows: usize,
    completed: AtomicUsize,
    on_progress: Arc<dyn Fn(f32) + Send + Sync>,
}

impl<B: Backend> Backend for ProgressBackend<B> {
    fn predict_window(&self, window: &[f32]) -> basic_pitch::Result<Posteriorgrams> {
        let result = self.inner.predict_window(window)?;
        let done = self.completed.fetch_add(1, Ordering::Relaxed) + 1;
        let frac = if self.total_windows == 0 {
            1.0
        } else {
            (done as f32 / self.total_windows as f32).clamp(0.0, 1.0)
        };
        (self.on_progress)(0.05 + frac * 0.90);
        Ok(result)
    }
}

/// Synchronously transcribe `audio` into refined piano-range [`NoteEvent`]s sorted by start time,
/// invoking `on_progress` with values in `0.0..=1.0`.
pub fn transcribe_audio_with_progress<F>(audio: &AudioData, on_progress: F) -> Result<Vec<NoteEvent>>
where
    F: Fn(f32) + Send + Sync + 'static,
{
    let progress: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(on_progress);
    progress(0.0);

    let resampled = resample_mono(&audio.samples, audio.sample_rate, TARGET_SAMPLE_RATE);
    progress(0.05);

    if resampled.is_empty() {
        progress(1.0);
        return Ok(Vec::new());
    }

    // Prepend 120ms of silence so notes starting right at t=0.000s produce a clean
    // local maximum for Basic Pitch's onset peak-picker (`argrelmax` ignores frame 0).
    const LEAD_PAD_MS: u64 = 120;
    let lead_pad_samples = (TARGET_SAMPLE_RATE as u64 * LEAD_PAD_MS / 1000) as usize;
    let mut padded_resampled = Vec::with_capacity(lead_pad_samples + resampled.len());
    padded_resampled.resize(lead_pad_samples, 0.0_f32);
    padded_resampled.extend_from_slice(&resampled);

    let orig_pad_samples = (audio.sample_rate as u64 * LEAD_PAD_MS / 1000) as usize;
    let mut padded_orig_samples = Vec::with_capacity(orig_pad_samples + audio.samples.len());
    padded_orig_samples.resize(orig_pad_samples, 0.0_f32);
    padded_orig_samples.extend_from_slice(&audio.samples);
    let padded_audio = AudioData {
        samples: padded_orig_samples,
        sample_rate: audio.sample_rate,
        duration_secs: audio.duration_secs + (LEAD_PAD_MS as f32 / 1000.0),
    };

    let total_windows = window_count(padded_resampled.len());
    let tract = TractBackend::new().context("failed to load bundled Basic Pitch ONNX model")?;
    let backend = ProgressBackend {
        inner: tract,
        total_windows,
        completed: AtomicUsize::new(0),
        on_progress: Arc::clone(&progress),
    };

    let threads = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
    let transcriber = BasicPitch::with_backend(backend).with_threads(threads);

    // Run inference once, then decode using piano-tuned NoteParams and waveform verification.
    let strict_params: NoteParams = piano_note_params();
    let transcription = transcriber
        .transcribe_with(&padded_resampled, &strict_params)
        .context("Basic Pitch inference failed")?;

    let mut notes =
        refine_piano_notes(&transcription.notes, &transcription.posteriorgrams, &padded_audio);

    // If strict piano onset thresholds yielded nothing (e.g. pure sine wave or ultra-soft pad),
    // re-decode the already-computed posteriorgrams with gentler thresholds without re-running NN!
    if notes.is_empty() {
        let soft_raw = transcription
            .decode_notes(&soft_piano_note_params())
            .context("Basic Pitch fallback decode failed")?;
        notes = refine_piano_notes(&soft_raw, &transcription.posteriorgrams, &padded_audio);
    }

    for n in &mut notes {
        n.start_time_ms = n.start_time_ms.saturating_sub(LEAD_PAD_MS);
        n.end_time_ms = n.end_time_ms.saturating_sub(LEAD_PAD_MS).max(n.start_time_ms);
    }

    progress(1.0);
    Ok(notes)
}

/// Spawn the complete background analysis pipeline for a local audio file:
/// 1. Decode audio file (`WAV`, `MP3`, `FLAC`) and report duration.
/// 2. If `isolate_piano` is enabled, run HTDemucs AI stem separation (`Stem::Other`) to strip
///    vocals, drums, and bass (falling back to offline piano-band DSP if model is unavailable).
/// 3. Transcribe isolated piano audio with piano-tuned Basic Pitch + harmonic/pitch-stability refinement.
pub fn spawn_full_analysis(
    path: PathBuf,
    isolate_piano: bool,
    wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
) -> mpsc::Receiver<TranscriptionEvent> {
    let (tx, rx) = mpsc::channel();

    thread::Builder::new()
        .name("piano-analyzer".to_string())
        .spawn(move || {
            let emit = |ev: TranscriptionEvent| {
                let _ = tx.send(ev);
                if let Some(wake) = &wake_ui {
                    wake();
                }
            };

            emit(TranscriptionEvent::Progress {
                fraction: 0.02,
                stage: "Decoding audio file...".to_string(),
            });

            let decoded = match loader::load_audio(&path) {
                Ok(audio) => audio,
                Err(err) => {
                    emit(TranscriptionEvent::Failed(err.to_string()));
                    return;
                }
            };

            emit(TranscriptionEvent::LoadedDuration(decoded.duration_secs));

            // Stage 1: 4-Stem HTDemucs Piano Isolation (0.05..0.52 when enabled).
            // Extracts both the rich `Stem::Other` piano stem and aligned `Stem::Vocals` stem
            // in one forward pass so residual vocal bleed can be cross-checked and removed.
            let (analysis_audio, vocals_audio, tx_start, tx_span) = if isolate_piano {
                let tx_iso = tx.clone();
                let wake_iso = wake_ui.clone();
                match isolate::isolate_piano_stem(&path, move |stage, p| {
                    let _ = tx_iso.send(TranscriptionEvent::Progress {
                        fraction: 0.05 + p.clamp(0.0, 1.0) * 0.47,
                        stage: stage.to_string(),
                    });
                    if let Some(wake) = &wake_iso {
                        wake();
                    }
                }) {
                    Ok(stems) => (stems.piano, stems.vocals, 0.52_f32, 0.46_f32),
                    Err(err) => {
                        eprintln!(
                            "AI piano isolation unavailable ({err}); falling back to offline DSP band filter"
                        );
                        emit(TranscriptionEvent::Progress {
                            fraction: 0.12,
                            stage: "Offline mode: filtering piano band (DSP)...".to_string(),
                        });
                        (
                            isolate::condition_piano_band(&decoded),
                            None,
                            0.15_f32,
                            0.82_f32,
                        )
                    }
                }
            } else {
                emit(TranscriptionEvent::Progress {
                    fraction: 0.08,
                    stage: "Conditioning piano frequency band...".to_string(),
                });
                (
                    isolate::condition_piano_band(&decoded),
                    None,
                    0.10_f32,
                    0.87_f32,
                )
            };

            // Warm up / cache the sampled Yamaha Grand Piano SoundFont in the background
            // on first run if not yet cached, without blocking transcription.
            if !synth::cached_grand_piano_sf2_path().is_file() {
                let _ = thread::Builder::new()
                    .name("soundfont-cache".to_string())
                    .spawn(|| {
                        if let Err(err) = synth::ensure_grand_piano_soundfont() {
                            eprintln!("Background Yamaha Grand Piano SF2 cache skipped: {err}");
                        }
                    });
            }

            // Stage 2: Dedicated High-Res Piano AI (ByteDance CRNN note+pedal ONNX)
            // + mask-pump stutter merger + cross-stem vocal-bleed rejection,
            // falling back cleanly to tuned Basic Pitch if offline/unavailable.
            let tx_hi = tx.clone();
            let wake_hi = wake_ui.clone();
            let hi_res = piano_onnx::transcribe_piano_onnx(
                &analysis_audio,
                PianoOnnxConfig::default(),
                move |stage, p| {
                    let _ = tx_hi.send(TranscriptionEvent::Progress {
                        fraction: (tx_start + p.clamp(0.0, 1.0) * tx_span).min(0.99),
                        stage: stage.to_string(),
                    });
                    if let Some(wake) = &wake_hi {
                        wake();
                    }
                },
            );

            match hi_res {
                Ok(res) if !res.notes.is_empty() => {
                    let clean_notes = piano_onnx::filter_vocal_bleed(
                        res.notes,
                        &analysis_audio,
                        vocals_audio.as_ref(),
                    );
                    if !clean_notes.is_empty() {
                        emit(TranscriptionEvent::Finished {
                            notes: clean_notes,
                            pedals: res.pedals,
                        });
                        return;
                    }
                    eprintln!(
                        "Vocal-bleed filter removed all candidates; trying Basic Pitch fallback..."
                    );
                }
                Ok(_) => {
                    eprintln!(
                        "High-Res Piano AI returned 0 notes; trying Basic Pitch fallback..."
                    );
                }
                Err(err) => {
                    eprintln!(
                        "High-Res Piano AI unavailable ({err}); falling back to Basic Pitch..."
                    );
                }
            }

            // Fallback: Piano-tuned Basic Pitch + waveform verification + vocal-bleed rejection.
            let tx_bp = tx.clone();
            let wake_bp = wake_ui.clone();
            let result = transcribe_audio_with_progress(&analysis_audio, move |p| {
                let stage = if p >= 0.98 {
                    "Refining piano notes (de-ghosting & vocal rejection)...".to_string()
                } else {
                    "Transcribing piano notes (Basic Pitch fallback)...".to_string()
                };
                let _ = tx_bp.send(TranscriptionEvent::Progress {
                    fraction: (tx_start + p.clamp(0.0, 1.0) * tx_span).min(0.99),
                    stage,
                });
                if let Some(wake) = &wake_bp {
                    wake();
                }
            });

            match result {
                Ok(notes) => {
                    let clean_notes = piano_onnx::filter_vocal_bleed(
                        notes,
                        &analysis_audio,
                        vocals_audio.as_ref(),
                    );
                    emit(TranscriptionEvent::Finished {
                        notes: clean_notes,
                        pedals: Vec::new(),
                    });
                }
                Err(err) => emit(TranscriptionEvent::Failed(err.to_string())),
            }
        })
        .expect("failed to spawn analysis thread");

    rx
}

/// Spawn transcription directly on already-decoded [`AudioData`] (used in unit tests).
#[cfg(test)]
pub fn spawn_transcription(
    audio: AudioData,
    wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
) -> mpsc::Receiver<TranscriptionEvent> {
    let (tx, rx) = mpsc::channel();

    thread::Builder::new()
        .name("basic-pitch-transcriber".to_string())
        .spawn(move || {
            let tx_progress = tx.clone();
            let wake_progress = wake_ui.clone();
            let result = transcribe_audio_with_progress(&audio, move |p| {
                let _ = tx_progress.send(TranscriptionEvent::Progress {
                    fraction: p,
                    stage: "Transcribing piano notes...".to_string(),
                });
                if let Some(wake) = &wake_progress {
                    wake();
                }
            });

            let event = match result {
                Ok(notes) => TranscriptionEvent::Finished {
                    notes,
                    pedals: Vec::new(),
                },
                Err(err) => TranscriptionEvent::Failed(err.to_string()),
            };
            let _ = tx.send(event);
            if let Some(wake) = &wake_ui {
                wake();
            }
        })
        .expect("failed to spawn transcription thread");

    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;
    use std::sync::Mutex;

    #[test]
    fn resample_identity_and_downsampling() {
        let sr = 44_100u32;
        let input: Vec<f32> = (0..sr as usize)
            .map(|i| 0.5 * (TAU * 440.0 * i as f32 / sr as f32).sin())
            .collect();

        let same = resample_mono(&input, sr, sr);
        assert_eq!(same.len(), input.len());

        let down = resample_mono(&input, sr, TARGET_SAMPLE_RATE);
        assert_eq!(down.len(), TARGET_SAMPLE_RATE as usize);
        let peak = down.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
        assert!((peak - 0.5).abs() < 0.05, "gain should be preserved, peak={peak}");
    }

    #[test]
    fn filter_and_sort_enforces_piano_range_and_ascending_time() {
        let notes = vec![
            NoteEvent { pitch: 109, start_time_ms: 100, end_time_ms: 200, velocity: 0.8 },
            NoteEvent { pitch: 64, start_time_ms: 500, end_time_ms: 700, velocity: 0.7 },
            NoteEvent { pitch: 20, start_time_ms: 50, end_time_ms: 150, velocity: 0.6 },
            NoteEvent { pitch: 60, start_time_ms: 500, end_time_ms: 400, velocity: 1.5 },
            NoteEvent { pitch: 21, start_time_ms: 100, end_time_ms: 300, velocity: -0.2 },
            NoteEvent { pitch: 108, start_time_ms: 900, end_time_ms: 1100, velocity: 0.5 },
        ];

        let result = filter_and_sort_notes(notes);
        assert_eq!(result.len(), 4);
        assert_eq!(result[0].pitch, 21);
        assert_eq!(result[0].velocity, 0.0);
        assert_eq!(result[1].pitch, 60);
        assert_eq!(result[1].end_time_ms, 500);
        assert_eq!(result[1].velocity, 1.0);
        assert_eq!(result[2].pitch, 64);
        assert_eq!(result[3].pitch, 108);
    }

    #[test]
    fn transcribe_a4_sine_wave_detects_midi_69() {
        let sr = 44_100u32;
        let duration_secs = 1.5_f32;
        let n = (sr as f32 * duration_secs) as usize;
        let samples: Vec<f32> = (0..n)
            .map(|i| 0.5 * (TAU * 440.0 * i as f32 / sr as f32).sin())
            .collect();
        let audio = AudioData {
            samples,
            sample_rate: sr,
            duration_secs,
        };

        let progress_log = Arc::new(Mutex::new(Vec::<f32>::new()));
        let log_clone = Arc::clone(&progress_log);

        let notes = transcribe_audio_with_progress(&audio, move |p| {
            log_clone.lock().unwrap().push(p);
        })
        .expect("transcription should succeed");

        assert!(
            notes.iter().any(|n| n.pitch == 69),
            "expected A4 (MIDI 69) in transcribed notes: {notes:?}"
        );
        let log = progress_log.lock().unwrap();
        assert!(log.len() >= 3);
        assert_eq!(*log.last().unwrap(), 1.0);
    }

    #[test]
    fn spawn_transcription_emits_progress_and_finished() {
        let sr = TARGET_SAMPLE_RATE;
        let samples: Vec<f32> = (0..sr as usize)
            .map(|i| 0.5 * (TAU * 440.0 * i as f32 / sr as f32).sin())
            .collect();
        let audio = AudioData {
            samples,
            sample_rate: sr,
            duration_secs: 1.0,
        };

        let rx = spawn_transcription(audio, None);
        let mut saw_progress = false;
        let mut finished_notes = None;

        for ev in rx {
            match ev {
                TranscriptionEvent::Progress { .. } => saw_progress = true,
                TranscriptionEvent::Finished { notes, .. } => {
                    finished_notes = Some(notes);
                    break;
                }
                TranscriptionEvent::Failed(err) => panic!("unexpected error: {err}"),
                TranscriptionEvent::LoadedDuration(_) => {}
            }
        }

        assert!(saw_progress);
        let notes = finished_notes.expect("should finish");
        assert!(notes.iter().any(|n| n.pitch == 69));
    }

    #[test]
    #[ignore = "performance check: run with `cargo test --release -- --ignored --nocapture`"]
    fn benchmark_3_minute_song_transcription_under_30s() {
        let sr = 44_100u32;
        let duration_secs = 180.0_f32;
        let total_samples = (sr as f32 * duration_secs) as usize;
        let freqs = [261.63_f32, 329.63, 392.0, 523.25];
        let samples: Vec<f32> = (0..total_samples)
            .map(|i| {
                let sec = i / (sr as usize);
                let freq = freqs[sec % freqs.len()];
                0.4 * (TAU * freq * i as f32 / sr as f32).sin()
            })
            .collect();
        let audio = AudioData {
            samples,
            sample_rate: sr,
            duration_secs,
        };

        let start = std::time::Instant::now();
        let notes = transcribe_audio_with_progress(&audio, |_| {})
            .expect("3-minute transcription should succeed");
        let elapsed = start.elapsed();
        println!(
            "Transcribed 3-minute 44.1kHz song in {:.2}s ({} notes detected)",
            elapsed.as_secs_f32(),
            notes.len()
        );
        assert!(!notes.is_empty());
        assert!(
            elapsed.as_secs_f32() < 30.0,
            "expected < 30s, took {:.2}s",
            elapsed.as_secs_f32()
        );
    }
}
