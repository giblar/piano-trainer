//! AI Piano Isolation via HTDemucs (`stem-splitter-core`) + offline piano DSP fallback.
//!
//! Strips vocals, drums, and bass using Meta's HTDemucs neural network (`Stem::Other`)
//! so Basic Pitch focuses exclusively on the piano/harmonic accompaniment.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use anyhow::{Context, Result};
use stem_splitter_core::{SplitOptions, SplitProgress, Stem};

use crate::audio::loader;
use crate::types::AudioData;

/// Isolated piano stem (`Stem::Other`) paired with the time-aligned `Stem::Vocals`
/// extracted from the same 4-stem HTDemucs pass so residual vocal bleed can be rejected.
#[derive(Debug, Clone)]
pub struct IsolatedPianoStems {
    pub piano: AudioData,
    pub vocals: Option<AudioData>,
}

type ProgressHook = Box<dyn Fn(&str, f32) + Send + 'static>;

static REGISTER_HOOKS: Once = Once::new();
static ACTIVE_HOOK: Mutex<Option<ProgressHook>> = Mutex::new(None);
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn ensure_global_hooks() {
    REGISTER_HOOKS.call_once(|| {
        let last_dl_pct = std::sync::atomic::AtomicU64::new(u64::MAX);
        stem_splitter_core::set_download_progress_callback(move |done, total| {
            let frac = if total > 0 {
                (done as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pct_key = (frac * 100.0).round() as u64;
            if last_dl_pct.swap(pct_key, Ordering::Relaxed) == pct_key && done < total {
                return;
            }
            let mb_done = done as f64 / (1024.0 * 1024.0);
            let mb_total = total as f64 / (1024.0 * 1024.0);
            let stage = if total > 0 {
                format!("Downloading AI piano isolator ({mb_done:.0}/{mb_total:.0} MB)...")
            } else {
                "Downloading AI piano isolator...".to_string()
            };
            if let Ok(guard) = ACTIVE_HOOK.lock() {
                if let Some(cb) = guard.as_ref() {
                    cb(&stage, frac * 0.25);
                }
            }
        });

        stem_splitter_core::set_split_progress_callback(|progress| {
            let (stage, frac) = match progress {
                SplitProgress::Stage("resolve_model") => {
                    ("Checking AI piano isolator model...".to_string(), 0.05)
                }
                SplitProgress::Stage("engine_preload") => {
                    ("Loading HTDemucs neural network...".to_string(), 0.25)
                }
                SplitProgress::Stage("read_audio") => {
                    ("Preparing stereo audio for stem separation...".to_string(), 0.28)
                }
                SplitProgress::Stage("infer") => {
                    ("Isolating piano (removing vocals, drums & bass)...".to_string(), 0.30)
                }
                SplitProgress::Stage("write_stems") => {
                    ("Writing isolated piano stem...".to_string(), 0.94)
                }
                SplitProgress::Stage("finalize") => {
                    ("Finalizing isolated piano stem...".to_string(), 0.99)
                }
                SplitProgress::Stage(label) => {
                    (format!("Isolating piano ({label})..."), 0.30)
                }
                SplitProgress::Chunks {
                    done,
                    total,
                    percent,
                } => {
                    let p = (percent / 100.0).clamp(0.0, 1.0);
                    (
                        format!("Isolating piano (removing vocals/drums/bass {done}/{total})..."),
                        0.30 + p * 0.62,
                    )
                }
                SplitProgress::Writing { percent, .. } => {
                    let p = (percent / 100.0).clamp(0.0, 1.0);
                    ("Preparing isolated piano audio...".to_string(), 0.94 + p * 0.05)
                }
                SplitProgress::Finished => ("Piano isolated".to_string(), 1.0),
            };
            if let Ok(guard) = ACTIVE_HOOK.lock() {
                if let Some(cb) = guard.as_ref() {
                    cb(&stage, frac);
                }
            }
        });
    });
}

/// Isolate the harmonic/piano stem (`Stem::Other`) AND aligned `Stem::Vocals`
/// from `input_path` using 4-stem HTDemucs ONNX (`stem-splitter-core`) in one pass.
///
/// `on_progress` receives `(stage_label, fraction_0_to_1)`.
pub fn isolate_piano_stem<F>(input_path: &Path, on_progress: F) -> Result<IsolatedPianoStems>
where
    F: Fn(&str, f32) + Send + 'static,
{
    ensure_global_hooks();

    if let Ok(mut guard) = ACTIVE_HOOK.lock() {
        *guard = Some(Box::new(on_progress));
    }

    let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_dir = std::env::temp_dir().join(format!(
        "piano_trainer_stem_{}_{}",
        std::process::id(),
        id
    ));
    std::fs::create_dir_all(&temp_dir).context("failed to create temp directory for stem isolation")?;

    let opts = SplitOptions {
        output_dir: temp_dir.to_string_lossy().to_string(),
        ..SplitOptions::default()
    };

    let result = (|| -> Result<IsolatedPianoStems> {
        let input_str = input_path
            .to_str()
            .context("audio file path contains invalid UTF-8")?;

        let exports = stem_splitter_core::extract_file(
            input_str,
            None,
            &[Stem::Other, Stem::Vocals],
            opts,
        )
        .map_err(|e| anyhow::anyhow!("HTDemucs piano isolation failed: {e}"))?;

        let other = exports
            .iter()
            .find(|e| e.stem == Stem::Other)
            .context("HTDemucs did not produce an 'other' (piano/keys) stem")?;

        let mut piano = loader::load_audio(Path::new(&other.path))
            .context("failed to load isolated piano stem WAV")?;
        let mut vocals = exports
            .iter()
            .find(|e| e.stem == Stem::Vocals)
            .and_then(|v| loader::load_audio(Path::new(&v.path)).ok());

        // Apply the exact same quiet-stem gain scaling to both stems so their energy ratio stays true.
        let gain = quiet_boost_gain(&piano.samples);
        if (gain - 1.0).abs() > 1e-4 {
            scale_samples(&mut piano.samples, gain);
            if let Some(v) = vocals.as_mut() {
                scale_samples(&mut v.samples, gain);
            }
        }
        Ok(IsolatedPianoStems { piano, vocals })
    })();

    // Clear active hook and clean up temp WAVs immediately.
    if let Ok(mut guard) = ACTIVE_HOOK.lock() {
        *guard = None;
    }
    let _ = std::fs::remove_dir_all(&temp_dir);

    result
}

fn quiet_boost_gain(samples: &[f32]) -> f32 {
    let peak = samples
        .iter()
        .copied()
        .filter(|s| s.is_finite())
        .fold(0.0_f32, |acc, x| acc.max(x.abs()));

    if peak > 0.01 && peak < 0.28 {
        (0.55 / peak).min(4.0)
    } else {
        1.0
    }
}

fn scale_samples(samples: &mut [f32], gain: f32) {
    for s in samples.iter_mut() {
        if s.is_finite() {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }
}

/// If the isolated piano stem is very quiet (common when piano sits behind loud vocals/drums),
/// gently raise gain so onset detection does not miss real notes.
#[cfg(test)]
pub fn boost_if_very_quiet(samples: &mut [f32]) {
    let gain = quiet_boost_gain(samples);
    if (gain - 1.0).abs() > 1e-4 {
        scale_samples(samples, gain);
    }
}

/// Lightweight offline piano-band conditioning (2nd-order high-pass @ 26 Hz + low-pass @ 4300 Hz)
/// used when AI stem isolation is disabled or unavailable offline.
pub fn condition_piano_band(audio: &AudioData) -> AudioData {
    if audio.samples.is_empty() || audio.sample_rate < 8_000 {
        return audio.clone();
    }
    let sr = audio.sample_rate as f32;
    let hp = biquad_highpass(&audio.samples, sr, 26.0, 0.707);
    let bp = biquad_lowpass(&hp, sr, 4300.0_f32.min(sr * 0.45), 0.707);
    AudioData {
        samples: bp,
        sample_rate: audio.sample_rate,
        duration_secs: audio.duration_secs,
    }
}

fn biquad_highpass(samples: &[f32], sr: f32, cutoff_hz: f32, q: f32) -> Vec<f32> {
    let w0 = std::f32::consts::TAU * cutoff_hz / sr;
    let cos_w0 = w0.cos();
    let alpha = w0.sin() / (2.0 * q);
    let a0 = 1.0 + alpha;
    let b0 = ((1.0 + cos_w0) * 0.5) / a0;
    let b1 = -(1.0 + cos_w0) / a0;
    let b2 = ((1.0 + cos_w0) * 0.5) / a0;
    let a1 = (-2.0 * cos_w0) / a0;
    let a2 = (1.0 - alpha) / a0;
    apply_biquad(samples, b0, b1, b2, a1, a2)
}

fn biquad_lowpass(samples: &[f32], sr: f32, cutoff_hz: f32, q: f32) -> Vec<f32> {
    let w0 = std::f32::consts::TAU * cutoff_hz / sr;
    let cos_w0 = w0.cos();
    let alpha = w0.sin() / (2.0 * q);
    let a0 = 1.0 + alpha;
    let b0 = ((1.0 - cos_w0) * 0.5) / a0;
    let b1 = (1.0 - cos_w0) / a0;
    let b2 = ((1.0 - cos_w0) * 0.5) / a0;
    let a1 = (-2.0 * cos_w0) / a0;
    let a2 = (1.0 - alpha) / a0;
    apply_biquad(samples, b0, b1, b2, a1, a2)
}

fn apply_biquad(samples: &[f32], b0: f32, b1: f32, b2: f32, a1: f32, a2: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(samples.len());
    let (mut x1, mut x2, mut y1, mut y2) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    for &x0 in samples {
        let x0 = if x0.is_finite() { x0 } else { 0.0 };
        let y0 = b0 * x0 + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        x2 = x1;
        x1 = x0;
        y2 = y1;
        y1 = y0;
        out.push(y0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn boost_only_scales_very_quiet_audio() {
        let mut quiet = vec![0.05, -0.10, 0.02];
        boost_if_very_quiet(&mut quiet);
        let peak = quiet.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!((peak - 0.40).abs() < 0.01);

        let mut healthy = vec![0.5, -0.4];
        boost_if_very_quiet(&mut healthy);
        assert_eq!(healthy, vec![0.5, -0.4]);
    }

    #[test]
    fn condition_piano_band_preserves_440hz_and_attenuates_10khz() {
        let sr = 44_100u32;
        let n = 4410usize;
        let make_sine = |hz: f32| -> AudioData {
            AudioData {
                samples: (0..n)
                    .map(|i| 0.5 * (TAU * hz * i as f32 / sr as f32).sin())
                    .collect(),
                sample_rate: sr,
                duration_secs: n as f32 / sr as f32,
            }
        };

        let mid = condition_piano_band(&make_sine(440.0));
        let mid_rms = (mid.samples[500..].iter().map(|x| x * x).sum::<f32>()
            / (n - 500) as f32)
            .sqrt();
        assert!(mid_rms > 0.30, "440 Hz should pass cleanly, rms={mid_rms}");

        let high = condition_piano_band(&make_sine(12_000.0));
        let high_rms = (high.samples[500..].iter().map(|x| x * x).sum::<f32>()
            / (n - 500) as f32)
            .sqrt();
        assert!(high_rms < 0.08, "12 kHz hiss should be attenuated, rms={high_rms}");
    }

    #[test]
    #[ignore = "downloads & caches HTDemucs ONNX model (~210 MB) and runs real CPU inference"]
    fn verify_htdemucs_piano_isolation_live() {
        use std::fs::File;
        use std::io::Write;

        // Synthesize 2s of stereo C4 + E4 + G4 chord WAV at 44.1 kHz.
        let sr = 44_100u32;
        let frames = sr as usize * 2;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let s = 0.22 * (TAU * 261.63 * t).sin()
                + 0.22 * (TAU * 329.63 * t).sin()
                + 0.22 * (TAU * 392.00 * t).sin();
            let v = (s * i16::MAX as f32) as i16;
            samples.push(v);
            samples.push(v);
        }

        let data_size = (samples.len() * 2) as u32;
        let mut wav = Vec::with_capacity((44 + data_size) as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_size).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&sr.to_le_bytes());
        wav.extend_from_slice(&(sr * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_size.to_le_bytes());
        for s in samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }

        let path = std::env::temp_dir().join(format!(
            "piano_trainer_htdemucs_live_{}.wav",
            std::process::id()
        ));
        File::create(&path).unwrap().write_all(&wav).unwrap();

        let isolated = isolate_piano_stem(&path, |stage, p| {
            println!("[{:3.0}%] {stage}", p * 100.0);
        })
        .expect("HTDemucs piano isolation should succeed");
        let _ = std::fs::remove_file(&path);

        assert_eq!(isolated.piano.sample_rate, 44_100);
        assert!(isolated.piano.duration_secs > 1.8);
        let peak = isolated
            .piano
            .samples
            .iter()
            .fold(0.0_f32, |a, &b| a.max(b.abs()));
        println!(
            "Isolated piano stem peak={peak:.3}, dur={:.2}s, has_vocals={}",
            isolated.piano.duration_secs,
            isolated.vocals.is_some()
        );
        assert!(peak > 0.05, "expected piano chord energy in isolated stem");
    }
}
