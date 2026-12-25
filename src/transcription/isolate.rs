//! Dedicated AI Piano Isolation via **HTDemucs 6-Stem ONNX** (`drums, bass, other, vocals, guitar, piano`)
//! with 4-stem `stem-splitter-core` and offline DSP band-filter fallbacks.
//!
//! Extracting the dedicated `piano` stem (index 5) strips vocals, drums, bass, guitar, and
//! non-piano strings/synths simultaneously, while also returning the aligned `vocals` stem (index 3)
//! from the same forward pass so downstream transcription can reject any residual vocal bleed.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use std::thread;

use anyhow::{anyhow, Context, Result};
use directories::ProjectDirs;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::TensorRef;
use stem_splitter_core::{SplitOptions, SplitProgress, Stem};

use crate::audio::loader;
use crate::transcription::basic_pitch::resample_mono;
use crate::types::AudioData;

/// Official MIT-licensed ONNX export of Meta's 6-stem `htdemucs_6s` model (fp16 weights, ~131 MB).
pub const HTDEMUCS_6S_URL: &str =
    "https://huggingface.co/StemSplitio/htdemucs-6s-onnx/resolve/main/htdemucs_6s_fp16weights.onnx";
const HTDEMUCS_6S_FILENAME: &str = "htdemucs_6s_fp16weights.onnx";
const MIN_VALID_6S_BYTES: u64 = 50 * 1024 * 1024;

const DEMUCS_SAMPLE_RATE: u32 = 44_100;
const DEMUCS_SEGMENT_SAMPLES: usize = 343_980; // 7.8s @ 44.1 kHz
const DEMUCS_OVERLAP_SAMPLES: usize = DEMUCS_SEGMENT_SAMPLES / 4; // 85,995 (25% overlap)
const DEMUCS_STRIDE_SAMPLES: usize = DEMUCS_SEGMENT_SAMPLES - DEMUCS_OVERLAP_SAMPLES; // 257,985
const STEM_IDX_VOCALS: usize = 3;
const STEM_IDX_PIANO: usize = 5;

/// Isolated piano stem paired with the time-aligned vocals stem (when available)
/// so transcription can cross-check and eliminate any vocal bleed.
#[derive(Debug, Clone)]
pub struct IsolatedPianoStems {
    pub piano: AudioData,
    pub vocals: Option<AudioData>,
}

type ProgressHook = Box<dyn Fn(&str, f32) + Send + 'static>;

static REGISTER_HOOKS: Once = Once::new();
static ACTIVE_HOOK: Mutex<Option<ProgressHook>> = Mutex::new(None);
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Local cache path for `htdemucs_6s_fp16weights.onnx`.
pub fn htdemucs_6s_cache_path() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("com", "piano-trainer", "piano-trainer") {
        dirs.cache_dir().join("models").join(HTDEMUCS_6S_FILENAME)
    } else {
        std::env::temp_dir()
            .join("piano-trainer")
            .join("models")
            .join(HTDEMUCS_6S_FILENAME)
    }
}

/// Ensure `htdemucs_6s_fp16weights.onnx` is cached locally, downloading it once if needed.
pub fn ensure_htdemucs_6s_model<F>(on_progress: &F) -> Result<PathBuf>
where
    F: Fn(&str, f32),
{
    let path = htdemucs_6s_cache_path();
    if fs::metadata(&path)
        .map(|m| m.is_file() && m.len() >= MIN_VALID_6S_BYTES)
        .unwrap_or(false)
    {
        return Ok(path);
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context("failed to create model cache directory")?;
    }

    on_progress("Downloading 6-Stem Piano Isolator AI (~131 MB)...", 0.02);

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .context("failed to build HTTP client for HTDemucs 6-stem download")?;
    let mut resp = client
        .get(HTDEMUCS_6S_URL)
        .send()
        .context("failed to download HTDemucs 6-stem model")?
        .error_for_status()
        .context("HTTP error downloading HTDemucs 6-stem model")?;

    let total = resp.content_length().unwrap_or(0);
    let part_path = path.with_extension("onnx.part");
    let mut file = File::create(&part_path).context("failed to create temporary model file")?;

    let mut buf = [0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    let mut last_pct: u64 = u64::MAX;

    loop {
        let n = resp
            .read(&mut buf)
            .context("error reading HTDemucs 6-stem download stream")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .context("error writing HTDemucs 6-stem model to cache")?;
        downloaded += n as u64;

        if total > 0 {
            let frac = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
            let pct = (frac * 100.0).round() as u64;
            if pct != last_pct {
                last_pct = pct;
                let mb_done = downloaded as f64 / (1024.0 * 1024.0);
                let mb_total = total as f64 / (1024.0 * 1024.0);
                on_progress(
                    &format!("Downloading 6-Stem Piano Isolator ({mb_done:.0}/{mb_total:.0} MB)..."),
                    frac * 0.22,
                );
            }
        }
    }
    file.flush()?;
    drop(file);

    if downloaded < MIN_VALID_6S_BYTES {
        let _ = fs::remove_file(&part_path);
        return Err(anyhow!(
            "downloaded HTDemucs 6-stem file was unexpectedly small ({downloaded} bytes)"
        ));
    }

    fs::rename(&part_path, &path).context("failed to finalize cached HTDemucs 6-stem model")?;
    Ok(path)
}

fn make_overlap_window(n: usize, overlap: usize) -> Vec<f32> {
    let mut w = vec![1.0_f32; n];
    if overlap > 1 {
        let denom = (overlap - 1) as f32;
        for i in 0..overlap.min(n) {
            let fade = i as f32 / denom;
            w[i] = fade;
            w[n - 1 - i] = fade;
        }
    }
    w
}

/// Extract the dedicated **`piano`** stem (index 5) AND aligned **`vocals`** stem (index 3)
/// using Meta's 6-stem `htdemucs_6s` ONNX model (`drums, bass, other, vocals, guitar, piano`).
pub fn isolate_piano_6stem<F>(input_path: &Path, on_progress: &F) -> Result<IsolatedPianoStems>
where
    F: Fn(&str, f32),
{
    let model_path = ensure_htdemucs_6s_model(on_progress)?;

    on_progress("Preparing stereo audio for 6-stem piano isolation...", 0.24);
    let stereo = loader::load_audio_stereo(input_path)
        .context("failed to decode stereo audio for HTDemucs 6-stem")?;

    let (left, right) = if stereo.sample_rate == DEMUCS_SAMPLE_RATE {
        (stereo.left, stereo.right)
    } else {
        (
            resample_mono(&stereo.left, stereo.sample_rate, DEMUCS_SAMPLE_RATE),
            resample_mono(&stereo.right, stereo.sample_rate, DEMUCS_SAMPLE_RATE),
        )
    };
    let total = left.len().min(right.len());
    if total == 0 {
        return Err(anyhow!("empty audio passed to HTDemucs 6-stem"));
    }

    on_progress("Loading HTDemucs 6-stem neural network...", 0.28);
    let threads = thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(4);

    let mut session = Session::builder()
        .map_err(|e| anyhow!("failed to create ORT session builder: {e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| anyhow!("failed to set ORT optimization level: {e}"))?
        .with_intra_threads(threads)
        .map_err(|e| anyhow!("failed to set ORT intra threads: {e}"))?
        .with_inter_threads(1)
        .map_err(|e| anyhow!("failed to set ORT inter threads: {e}"))?
        .commit_from_file(&model_path)
        .map_err(|e| anyhow!("failed to load htdemucs_6s_fp16weights.onnx: {e}"))?;

    let n_chunks = total.div_ceil(DEMUCS_STRIDE_SAMPLES).max(1);
    let window = make_overlap_window(DEMUCS_SEGMENT_SAMPLES, DEMUCS_OVERLAP_SAMPLES);

    let mut piano_mono = vec![0.0_f32; total];
    let mut vocals_mono = vec![0.0_f32; total];
    let mut weight = vec![0.0_f32; total];
    let mut chunk_buf = vec![0.0_f32; 2 * DEMUCS_SEGMENT_SAMPLES];

    for chunk_idx in 0..n_chunks {
        let start = chunk_idx * DEMUCS_STRIDE_SAMPLES;
        let end = (start + DEMUCS_SEGMENT_SAMPLES).min(total);
        let clen = end - start;

        let frac = 0.30 + (chunk_idx as f32 / n_chunks as f32) * 0.67;
        on_progress(
            &format!(
                "Extracting piano stem (removing vocals, guitar, strings, drums & bass {}/{})...",
                chunk_idx + 1,
                n_chunks
            ),
            frac,
        );

        chunk_buf.fill(0.0);
        chunk_buf[..clen].copy_from_slice(&left[start..end]);
        chunk_buf[DEMUCS_SEGMENT_SAMPLES..DEMUCS_SEGMENT_SAMPLES + clen]
            .copy_from_slice(&right[start..end]);

        let mix_tensor = TensorRef::from_array_view(
            ([1usize, 2, DEMUCS_SEGMENT_SAMPLES], chunk_buf.as_slice()),
        )
        .map_err(|e| anyhow!("failed to construct mix tensor: {e}"))?;

        let outputs = session
            .run(ort::inputs!["mix" => mix_tensor])
            .map_err(|e| anyhow!("HTDemucs 6-stem inference failed on chunk {chunk_idx}: {e}"))?;

        let stems_val = outputs
            .get("stems")
            .or_else(|| if outputs.len() > 0 { Some(&outputs[0]) } else { None })
            .ok_or_else(|| anyhow!("HTDemucs 6-stem returned no 'stems' output"))?;

        let (shape, data) = stems_val
            .try_extract_tensor::<f32>()
            .map_err(|e| anyhow!("failed to extract HTDemucs 6-stem output tensor: {e}"))?;
        if shape.len() != 4
            || shape[0] != 1
            || shape[1] != 6
            || shape[2] != 2
            || shape[3] as usize != DEMUCS_SEGMENT_SAMPLES
        {
            return Err(anyhow!(
                "unexpected HTDemucs 6-stem output shape: {:?} (expected [1, 6, 2, {}])",
                shape,
                DEMUCS_SEGMENT_SAMPLES
            ));
        }

        let ch_stride = DEMUCS_SEGMENT_SAMPLES;
        let stem_stride = 2 * DEMUCS_SEGMENT_SAMPLES;

        let p_left = &data[STEM_IDX_PIANO * stem_stride..STEM_IDX_PIANO * stem_stride + clen];
        let p_right = &data[STEM_IDX_PIANO * stem_stride + ch_stride
            ..STEM_IDX_PIANO * stem_stride + ch_stride + clen];

        let v_left = &data[STEM_IDX_VOCALS * stem_stride..STEM_IDX_VOCALS * stem_stride + clen];
        let v_right = &data[STEM_IDX_VOCALS * stem_stride + ch_stride
            ..STEM_IDX_VOCALS * stem_stride + ch_stride + clen];

        for i in 0..clen {
            let w = window[i];
            piano_mono[start + i] += 0.5 * (p_left[i] + p_right[i]) * w;
            vocals_mono[start + i] += 0.5 * (v_left[i] + v_right[i]) * w;
            weight[start + i] += w;
        }
    }

    for i in 0..total {
        let inv = 1.0 / weight[i].max(1e-8);
        piano_mono[i] *= inv;
        vocals_mono[i] *= inv;
    }

    // Apply matching quiet-stem gain scaling to BOTH piano and vocals so their energy ratio stays true!
    let gain = compute_quiet_boost_gain(&piano_mono);
    if (gain - 1.0).abs() > 1e-4 {
        apply_gain(&mut piano_mono, gain);
        apply_gain(&mut vocals_mono, gain);
    }

    let duration_secs = total as f32 / DEMUCS_SAMPLE_RATE as f32;
    on_progress("Piano stem isolated", 1.0);

    Ok(IsolatedPianoStems {
        piano: AudioData {
            samples: piano_mono,
            sample_rate: DEMUCS_SAMPLE_RATE,
            duration_secs,
        },
        vocals: Some(AudioData {
            samples: vocals_mono,
            sample_rate: DEMUCS_SAMPLE_RATE,
            duration_secs,
        }),
    })
}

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
                format!("Downloading 4-stem fallback isolator ({mb_done:.0}/{mb_total:.0} MB)...")
            } else {
                "Downloading 4-stem fallback isolator...".to_string()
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
                    ("Checking 4-stem isolator model...".to_string(), 0.05)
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
                    ("Writing isolated stems...".to_string(), 0.94)
                }
                SplitProgress::Stage("finalize") => {
                    ("Finalizing isolated piano stem...".to_string(), 0.99)
                }
                SplitProgress::Stage(label) => (format!("Isolating piano ({label})..."), 0.30),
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

/// Fallback 4-stem isolation via `stem-splitter-core`, returning both `Stem::Other` and `Stem::Vocals`.
pub fn isolate_piano_4stem_with_vocals<F>(
    input_path: &Path,
    on_progress: F,
) -> Result<IsolatedPianoStems>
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
    std::fs::create_dir_all(&temp_dir)
        .context("failed to create temp directory for stem isolation")?;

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
        .map_err(|e| anyhow::anyhow!("HTDemucs 4-stem isolation failed: {e}"))?;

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

        let gain = compute_quiet_boost_gain(&piano.samples);
        if (gain - 1.0).abs() > 1e-4 {
            apply_gain(&mut piano.samples, gain);
            if let Some(v) = vocals.as_mut() {
                apply_gain(&mut v.samples, gain);
            }
        }
        Ok(IsolatedPianoStems { piano, vocals })
    })();

    if let Ok(mut guard) = ACTIVE_HOOK.lock() {
        *guard = None;
    }
    let _ = std::fs::remove_dir_all(&temp_dir);

    result
}

/// Primary AI piano isolation entrypoint:
/// 1. Dedicated 6-stem **HTDemucs 6s** (`piano` + `vocals` stems).
/// 2. Falls back to 4-stem `stem-splitter-core` (`other` + `vocals`) if 6-stem model is unavailable.
pub fn isolate_piano_with_vocals<F>(input_path: &Path, on_progress: F) -> Result<IsolatedPianoStems>
where
    F: Fn(&str, f32) + Send + 'static,
{
    match isolate_piano_6stem(input_path, &on_progress) {
        Ok(stems) => Ok(stems),
        Err(err_6s) => {
            eprintln!("HTDemucs 6-stem unavailable ({err_6s}); trying 4-stem HTDemucs fallback...");
            isolate_piano_4stem_with_vocals(input_path, on_progress)
        }
    }
}

fn compute_quiet_boost_gain(samples: &[f32]) -> f32 {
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

fn apply_gain(samples: &mut [f32], gain: f32) {
    for s in samples.iter_mut() {
        if s.is_finite() {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }
}

/// If an isolated piano stem is very quiet, gently raise gain while preserving healthy recordings.
#[cfg(test)]
pub fn boost_if_very_quiet(samples: &mut [f32]) {
    let gain = compute_quiet_boost_gain(samples);
    if (gain - 1.0).abs() > 1e-4 {
        apply_gain(samples, gain);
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
    fn overlap_window_fades_smoothly_and_sums_to_one() {
        let n = 100;
        let overlap = 25;
        let w = make_overlap_window(n, overlap);
        assert!((w[0] - 0.0).abs() < 1e-6);
        assert!((w[overlap - 1] - 1.0).abs() < 1e-6);
        assert!((w[50] - 1.0).abs() < 1e-6);
        assert!((w[n - 1] - 0.0).abs() < 1e-6);
        for i in 0..overlap {
            assert!((w[i] + w[n - overlap + i] - 1.0).abs() < 1e-5);
        }
    }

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
        assert!(
            high_rms < 0.08,
            "12 kHz hiss should be attenuated, rms={high_rms}"
        );
    }

    #[test]
    #[ignore = "uses cached/downloaded HTDemucs 6-stem ONNX (~131 MB) and runs real CPU inference"]
    fn verify_htdemucs_piano_isolation_live() {
        use crate::audio::synth::SongSynth;
        use crate::types::NoteEvent;
        use std::fs::File;
        use std::io::Write;

        let sr = 44_100u32;
        let chord = vec![
            NoteEvent { pitch: 60, start_time_ms: 200, end_time_ms: 1500, velocity: 0.85 },
            NoteEvent { pitch: 64, start_time_ms: 200, end_time_ms: 1500, velocity: 0.85 },
            NoteEvent { pitch: 67, start_time_ms: 200, end_time_ms: 1500, velocity: 0.85 },
        ];
        let mut synth = SongSynth::new(chord, sr, 0);
        let frames = sr as usize * 2;
        let mut left = vec![0.0_f32; frames];
        let mut right = vec![0.0_f32; frames];
        synth.render_stereo(&mut left, &mut right);

        let data_size = (frames * 4) as u32;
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
        for (&l, &r) in left.iter().zip(right.iter()) {
            wav.extend_from_slice(&((l.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
            wav.extend_from_slice(&((r.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
        }

        let path = std::env::temp_dir().join(format!(
            "piano_trainer_htdemucs6s_live_{}.wav",
            std::process::id()
        ));
        File::create(&path).unwrap().write_all(&wav).unwrap();

        let isolated = isolate_piano_with_vocals(&path, |stage, p| {
            println!("[{:3.0}%] {stage}", p * 100.0);
        })
        .expect("HTDemucs 6-stem piano isolation should succeed");
        let _ = std::fs::remove_file(&path);

        assert_eq!(isolated.piano.sample_rate, 44_100);
        assert!(isolated.piano.duration_secs > 1.8);
        let peak = isolated
            .piano
            .samples
            .iter()
            .fold(0.0_f32, |a, &b| a.max(b.abs()));
        println!(
            "Isolated 6-stem piano peak={peak:.3}, dur={:.2}s, has_vocals={}",
            isolated.piano.duration_secs,
            isolated.vocals.is_some()
        );
        assert!(peak > 0.05, "expected piano chord energy in dedicated piano stem");
    }
}
