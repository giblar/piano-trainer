//! Dedicated high-resolution acoustic piano transcription powered by ByteDance's
//! CRNN note+pedal regression model (Kong et al., IEEE/ACM TASLP 2021, MAESTRO note F1 = 96.77%).
//!
//! Runs locally via `ort` (ONNX Runtime) using the CC-BY 4.0 ONNX export cached in the user's
//! XDG/OS cache directory (`~/.cache/piano-trainer/models/piano_transcription.onnx`).

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::{anyhow, Context, Result};
use directories::ProjectDirs;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::TensorRef;

use crate::audio::synth::midi_to_hz;
use crate::transcription::basic_pitch::resample_mono;
use crate::transcription::refine::{goertzel_peak_mag, track_reference_rms};
use crate::types::{AudioData, NoteEvent, PIANO_MIN_MIDI};

/// Official CC-BY 4.0 ONNX conversion of ByteDance's High-Resolution Piano Transcription model.
pub const MODEL_URL: &str =
    "https://huggingface.co/LanOss/mobimml-piano-transcription/resolve/main/piano_transcription.onnx";
const MODEL_FILENAME: &str = "piano_transcription.onnx";
const MIN_VALID_MODEL_BYTES: u64 = 50 * 1024 * 1024;

pub const SAMPLE_RATE: u32 = 16_000;
pub const SEGMENT_SECONDS: usize = 10;
pub const SEGMENT_SAMPLES: usize = SAMPLE_RATE as usize * SEGMENT_SECONDS; // 160_000
pub const HOP_SAMPLES: usize = SEGMENT_SAMPLES / 2; // 80_000 (50% overlap)
pub const FRAMES_PER_SECOND: f64 = 100.0;
pub const NUM_CLASSES: usize = 88;
const LEAD_PAD_MS: u64 = 100;

/// Detected sustain pedal press interval (MIDI CC 64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PedalEvent {
    pub start_time_ms: u64,
    pub end_time_ms: u64,
}

/// Complete high-resolution piano transcription output (notes + sustain pedal).
#[derive(Debug, Clone)]
pub struct PianoTranscriptionResult {
    pub notes: Vec<NoteEvent>,
    pub pedals: Vec<PedalEvent>,
}

/// Post-processing thresholds matching Kong et al. (2021) `RegressionPostProcessor`.
#[derive(Debug, Clone, Copy)]
pub struct PianoOnnxConfig {
    pub onset_threshold: f32,
    pub offset_threshold: f32,
    pub frame_threshold: f32,
    pub pedal_offset_threshold: f32,
    /// Minimum normalized velocity (`0.0..=1.0`) to keep a detected note.
    pub min_velocity: f32,
    /// Minimum note duration in milliseconds.
    pub min_duration_ms: u64,
    /// Minimum local waveform RMS relative to track 90th-percentile RMS (rejects room noise/footsteps).
    pub min_local_rms_ratio: f32,
}

impl Default for PianoOnnxConfig {
    fn default() -> Self {
        Self {
            onset_threshold: 0.36,
            offset_threshold: 0.30,
            frame_threshold: 0.14,
            pedal_offset_threshold: 0.22,
            min_velocity: 0.16,
            min_duration_ms: 45,
            min_local_rms_ratio: 0.035,
        }
    }
}

/// Return the cache directory for `piano-trainer` models (e.g. `~/.cache/piano-trainer/models`).
pub fn model_cache_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("com", "piano-trainer", "piano-trainer") {
        dirs.cache_dir().join("models")
    } else {
        std::env::temp_dir().join("piano-trainer").join("models")
    }
}

/// Return the expected local path of `piano_transcription.onnx`.
pub fn model_cache_path() -> PathBuf {
    model_cache_dir().join(MODEL_FILENAME)
}

/// Ensure `piano_transcription.onnx` is present in the local cache, downloading it once if needed.
pub fn ensure_model<F>(on_progress: &F) -> Result<PathBuf>
where
    F: Fn(&str, f32),
{
    let path = model_cache_path();
    if fs::metadata(&path)
        .map(|m| m.is_file() && m.len() >= MIN_VALID_MODEL_BYTES)
        .unwrap_or(false)
    {
        return Ok(path);
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context("failed to create model cache directory")?;
    }

    on_progress("Downloading High-Res Piano AI model (~148 MB)...", 0.02);

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .context("failed to create HTTP client for model download")?;

    let mut resp = client
        .get(MODEL_URL)
        .send()
        .context("failed to download High-Res Piano AI model")?
        .error_for_status()
        .context("HTTP error downloading High-Res Piano AI model")?;

    let total = resp.content_length().unwrap_or(0);
    let part_path = path.with_extension("onnx.part");
    let mut file = File::create(&part_path).context("failed to create temporary model file")?;

    let mut buf = [0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    let mut last_pct: u64 = u64::MAX;

    loop {
        let n = resp
            .read(&mut buf)
            .context("error reading High-Res Piano AI model stream")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .context("error writing High-Res Piano AI model to cache")?;
        downloaded += n as u64;

        if total > 0 {
            let frac = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
            let pct = (frac * 100.0).round() as u64;
            if pct != last_pct {
                last_pct = pct;
                let mb_done = downloaded as f64 / (1024.0 * 1024.0);
                let mb_total = total as f64 / (1024.0 * 1024.0);
                on_progress(
                    &format!("Downloading High-Res Piano AI ({mb_done:.0}/{mb_total:.0} MB)..."),
                    frac * 0.25,
                );
            }
        }
    }
    file.flush()?;
    drop(file);

    if downloaded < MIN_VALID_MODEL_BYTES {
        let _ = fs::remove_file(&part_path);
        return Err(anyhow!(
            "downloaded piano model file was unexpectedly small ({downloaded} bytes)"
        ));
    }

    fs::rename(&part_path, &path).context("failed to finalize cached piano model")?;
    Ok(path)
}

/// Transcribe `audio` using ByteDance's High-Resolution Piano Transcription ONNX model.
#[allow(dead_code)]
pub fn transcribe_piano_onnx<F>(
    audio: &AudioData,
    config: PianoOnnxConfig,
    on_progress: F,
) -> Result<PianoTranscriptionResult>
where
    F: Fn(&str, f32),
{
    transcribe_piano_onnx_with_vocals(audio, None, config, on_progress)
}

/// Transcribe `audio` using ByteDance's High-Resolution Piano Transcription ONNX model,
/// optionally using the time-aligned `vocals` stem (from 4-stem HTDemucs) for chord-aware
/// vocal-bleed rejection alongside neural confidence, stutter-merging, and overtone de-ghosting.
pub fn transcribe_piano_onnx_with_vocals<F>(
    audio: &AudioData,
    vocals: Option<&AudioData>,
    config: PianoOnnxConfig,
    on_progress: F,
) -> Result<PianoTranscriptionResult>
where
    F: Fn(&str, f32),
{
    let model_path = ensure_model(&on_progress)?;
    transcribe_piano_onnx_with_model_and_vocals(audio, vocals, &model_path, config, on_progress)
}

/// Transcribe `audio` using a specific local `piano_transcription.onnx` file path.
#[allow(dead_code)]
pub fn transcribe_piano_onnx_with_model<F>(
    audio: &AudioData,
    model_path: &Path,
    config: PianoOnnxConfig,
    on_progress: F,
) -> Result<PianoTranscriptionResult>
where
    F: Fn(&str, f32),
{
    transcribe_piano_onnx_with_model_and_vocals(audio, None, model_path, config, on_progress)
}

/// Transcribe `audio` using a specific local `piano_transcription.onnx` file path and optional
/// aligned `vocals` stem for full neural+acoustic refinement.
pub fn transcribe_piano_onnx_with_model_and_vocals<F>(
    audio: &AudioData,
    vocals: Option<&AudioData>,
    model_path: &Path,
    config: PianoOnnxConfig,
    on_progress: F,
) -> Result<PianoTranscriptionResult>
where
    F: Fn(&str, f32),
{
    if audio.samples.is_empty() || audio.sample_rate == 0 {
        on_progress("Piano transcription complete", 1.0);
        return Ok(PianoTranscriptionResult {
            notes: Vec::new(),
            pedals: Vec::new(),
        });
    }

    on_progress("Resampling piano audio to 16 kHz...", 0.05);
    let resampled = resample_mono(&audio.samples, audio.sample_rate, SAMPLE_RATE);
    if resampled.is_empty() {
        return Ok(PianoTranscriptionResult {
            notes: Vec::new(),
            pedals: Vec::new(),
        });
    }

    // Prepend 100ms of silence so notes struck right at t=0.000s sit safely inside
    // the monotonic peak-picker window (neighbour = 2 frames = 20ms).
    let lead_pad_samples = (SAMPLE_RATE as u64 * LEAD_PAD_MS / 1000) as usize;
    let orig_padded_len = lead_pad_samples + resampled.len();
    let total_len = orig_padded_len.div_ceil(SEGMENT_SAMPLES) * SEGMENT_SAMPLES;

    let mut padded = vec![0.0_f32; total_len];
    padded[lead_pad_samples..orig_padded_len].copy_from_slice(&resampled);

    // Enframe with 50% overlap (hop = 5 seconds = 80,000 samples).
    let mut segments: Vec<&[f32]> = Vec::new();
    let mut pos = 0usize;
    while pos + SEGMENT_SAMPLES <= padded.len() {
        segments.push(&padded[pos..pos + SEGMENT_SAMPLES]);
        pos += HOP_SAMPLES;
    }
    let n_segments = segments.len();

    on_progress("Loading High-Res Piano AI neural network...", 0.12);
    let threads = thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(4);

    let mut session = Session::builder()
        .map_err(|e| anyhow!("failed to create ORT SessionBuilder: {e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| anyhow!("failed to set ORT optimization level: {e}"))?
        .with_intra_threads(threads)
        .map_err(|e| anyhow!("failed to set ORT intra threads: {e}"))?
        .with_inter_threads(1)
        .map_err(|e| anyhow!("failed to set ORT inter threads: {e}"))?
        .commit_from_file(model_path)
        .map_err(|e| anyhow!("failed to load piano_transcription.onnx: {e}"))?;

    let mut seg_reg_onset: Vec<Vec<f32>> = Vec::with_capacity(n_segments);
    let mut seg_reg_offset: Vec<Vec<f32>> = Vec::with_capacity(n_segments);
    let mut seg_frame: Vec<Vec<f32>> = Vec::with_capacity(n_segments);
    let mut seg_velocity: Vec<Vec<f32>> = Vec::with_capacity(n_segments);
    let mut seg_pedal_offset: Vec<Vec<f32>> = Vec::with_capacity(n_segments);
    let mut seg_pedal_frame: Vec<Vec<f32>> = Vec::with_capacity(n_segments);
    let mut seg_frames = 0usize;

    for (idx, seg) in segments.iter().enumerate() {
        let frac = 0.15 + (idx as f32 / n_segments.max(1) as f32) * 0.78;
        on_progress(
            &format!(
                "Transcribing piano (High-Res AI {}/{})...",
                idx + 1,
                n_segments
            ),
            frac,
        );

        let input_tensor = TensorRef::from_array_view(([1usize, SEGMENT_SAMPLES], *seg))
            .map_err(|e| anyhow!("failed to build input tensor: {e}"))?;
        let outputs = session
            .run(ort::inputs![input_tensor])
            .map_err(|e| anyhow!("High-Res Piano AI inference failed on chunk {idx}: {e}"))?;

        let extract = |name: &str, fallback_idx: usize, expected_cols: usize| -> Result<(usize, Vec<f32>)> {
            let val = outputs
                .get(name)
                .or_else(|| {
                    if fallback_idx < outputs.len() {
                        Some(&outputs[fallback_idx])
                    } else {
                        None
                    }
                })
                .ok_or_else(|| anyhow!("missing ONNX output '{name}' (index {fallback_idx})"))?;
            let (shape, data) = val
                .try_extract_tensor::<f32>()
                .map_err(|e| anyhow!("failed to extract tensor '{name}': {e}"))?;
            if shape.len() != 3 || shape[0] != 1 || shape[2] as usize != expected_cols {
                return Err(anyhow!(
                    "unexpected shape for '{name}': {:?} (expected [1, T, {expected_cols}])",
                    shape
                ));
            }
            Ok((shape[1] as usize, data.to_vec()))
        };

        let (t_on, reg_on) = extract("reg_onset_output", 0, NUM_CLASSES)?;
        let (_, reg_off) = extract("reg_offset_output", 1, NUM_CLASSES)?;
        let (_, frame) = extract("frame_output", 2, NUM_CLASSES)?;
        let (_, vel) = extract("velocity_output", 3, NUM_CLASSES)?;
        let (_, ped_off) = extract("reg_pedal_offset_output", 5, 1)?;
        let (_, ped_fr) = extract("pedal_frame_output", 6, 1)?;

        seg_frames = t_on;
        seg_reg_onset.push(reg_on);
        seg_reg_offset.push(reg_off);
        seg_frame.push(frame);
        seg_velocity.push(vel);
        seg_pedal_offset.push(ped_off);
        seg_pedal_frame.push(ped_fr);
    }

    on_progress("Decoding high-resolution piano notes & pedal...", 0.95);

    let max_frames = ((orig_padded_len as f64 / SAMPLE_RATE as f64) * FRAMES_PER_SECOND).ceil() as usize;
    let reg_onset = deframe(&seg_reg_onset, seg_frames, NUM_CLASSES, max_frames);
    let reg_offset = deframe(&seg_reg_offset, seg_frames, NUM_CLASSES, max_frames);
    let frame = deframe(&seg_frame, seg_frames, NUM_CLASSES, max_frames);
    let velocity = deframe(&seg_velocity, seg_frames, NUM_CLASSES, max_frames);
    let pedal_offset = deframe(&seg_pedal_offset, seg_frames, 1, max_frames);
    let pedal_frame = deframe(&seg_pedal_frame, seg_frames, 1, max_frames);

    let n_frames = reg_onset.len() / NUM_CLASSES;
    let mut enriched = decode_enriched_notes_regression(
        &reg_onset,
        &reg_offset,
        &frame,
        &velocity,
        n_frames,
        config,
    );
    let mut pedals = decode_pedals_regression(
        &pedal_frame,
        &pedal_offset,
        n_frames,
        config.pedal_offset_threshold,
    );

    // Remove the 100ms lead-in padding cleanly.
    for n in &mut enriched {
        n.note.start_time_ms = n.note.start_time_ms.saturating_sub(LEAD_PAD_MS);
        n.note.end_time_ms = n
            .note
            .end_time_ms
            .saturating_sub(LEAD_PAD_MS)
            .max(n.note.start_time_ms + config.min_duration_ms);
    }
    for p in &mut pedals {
        p.start_time_ms = p.start_time_ms.saturating_sub(LEAD_PAD_MS);
        p.end_time_ms = p.end_time_ms.saturating_sub(LEAD_PAD_MS).max(p.start_time_ms);
    }
    pedals.retain(|p| p.end_time_ms > p.start_time_ms + 40);

    // Measure acoustic features once per candidate note and run the 6-stage neural+acoustic
    // refinement pipeline to eliminate micro-blips, overtone ghosts, mask-pump stutters,
    // low-confidence bleed, and vocal-melody leakage while preserving real chords & ornaments.
    populate_acoustic_features(&mut enriched, audio);
    let mut notes = refine_decoded_piano_notes(enriched, audio, vocals, config.min_local_rms_ratio);

    notes.sort_by_key(|n| (n.start_time_ms, n.pitch));
    on_progress("Piano transcription complete", 1.0);

    Ok(PianoTranscriptionResult { notes, pedals })
}

/// Candidate note annotated with ByteDance neural confidences and narrowband acoustic features
/// so post-processing can distinguish real piano strikes from micro-blips, overtones, and bleed.
#[derive(Debug, Clone)]
pub(crate) struct DecodedPianoNote {
    pub note: NoteEvent,
    /// Peak `reg_onset_output` within ±2 frames (20ms) of the detected onset.
    pub onset_peak: f32,
    /// Mean `frame_output` over the first 500ms of the note (immune to long-pedal decay).
    pub early_frame_mean: f32,
    /// Mean `frame_output` over the full decoded note duration.
    pub full_frame_mean: f32,
    /// Local onset RMS divided by track 90th-percentile RMS.
    pub local_rms_ratio: f32,
    /// Narrowband Goertzel magnitude at fundamental `f0` in the piano stem.
    pub mag_piano: f32,
    /// Narrowband Goertzel magnitude at 2nd harmonic `2*f0` in the piano stem.
    pub mag_2f0: f32,
    /// Post-onset / pre-onset narrowband `f0` energy ratio across the onset boundary.
    pub attack_ratio: f32,
}

/// Populate acoustic waveform metrics (`local_rms_ratio`, `mag_piano`, `mag_2f0`, `attack_ratio`)
/// for each decoded candidate note against `audio`.
fn populate_acoustic_features(notes: &mut [DecodedPianoNote], audio: &AudioData) {
    if notes.is_empty() || audio.samples.is_empty() || audio.sample_rate == 0 {
        for n in notes {
            n.local_rms_ratio = 1.0;
            n.attack_ratio = 2.0;
        }
        return;
    }

    let ref_rms = track_reference_rms(audio);
    let sr = audio.sample_rate as f32;
    let total = audio.samples.len();

    for cand in notes {
        let start_ms = cand.note.start_time_ms;
        let dur_ms = cand.note.end_time_ms.saturating_sub(start_ms);
        let probe_ms = dur_ms.clamp(60, 140);

        let s0 = (((start_ms as f64 / 1000.0) * sr as f64) as usize).min(total);
        let s1 = ((((start_ms + probe_ms) as f64 / 1000.0) * sr as f64) as usize)
            .min(total)
            .max(s0);
        let seg = &audio.samples[s0..s1];

        if seg.is_empty() || ref_rms <= 1e-5 {
            cand.local_rms_ratio = 0.0;
            cand.mag_piano = 0.0;
            cand.mag_2f0 = 0.0;
            cand.attack_ratio = 1.0;
            continue;
        }

        let sum_sq: f32 = seg
            .iter()
            .map(|&x| if x.is_finite() { x * x } else { 0.0 })
            .sum();
        let local_rms = (sum_sq / seg.len() as f32).sqrt();
        cand.local_rms_ratio = local_rms / ref_rms;

        let f0 = midi_to_hz(cand.note.pitch);
        cand.mag_piano = goertzel_peak_mag(seg, sr, f0);
        cand.mag_2f0 = goertzel_peak_mag(seg, sr, f0 * 2.0);
        cand.attack_ratio = measure_f0_attack_ratio(audio, sr, cand.note.pitch, start_ms);
    }
}

/// Full 6-stage neural + acoustic refinement pipeline for ByteDance high-resolution piano notes:
/// 1. Silence, early-frame confidence, and ultra-short micro-blip gate.
/// 2. Chord-aware cross-stem vocal-bleed rejection (when `Stem::Vocals` is provided), run before
///    stutter-merging so vocal-melody leaks can never bridge across or inflate real notes.
/// 3. Neural + acoustic stem-separation mask-pump stutter merger (restores exact sustain length).
/// 4. Borderline neural onset gate (with chord-change and legato grace-note protection).
/// 5. Simultaneous upper-harmonic (`+12`/`+19`/`+24`) and sub-octave (`-12`) de-ghosting.
/// 6. Stray isolated short/weak micro-ghost cleanup.
pub(crate) fn refine_decoded_piano_notes(
    mut notes: Vec<DecodedPianoNote>,
    piano_audio: &AudioData,
    vocals_audio: Option<&AudioData>,
    min_local_rms_ratio: f32,
) -> Vec<NoteEvent> {
    if notes.is_empty() {
        return Vec::new();
    }

    notes = filter_silence_and_frame_ghosts(notes, min_local_rms_ratio);
    notes = filter_vocal_bleed_enriched(notes, piano_audio, vocals_audio);
    notes = merge_mask_pump_stutters_enriched(notes);
    notes = filter_weak_neural_onsets(notes);
    notes = suppress_piano_harmonic_ghosts(notes);
    notes = filter_stray_micro_ghosts(notes);

    notes.sort_by_key(|c| (c.note.start_time_ms, c.note.pitch));
    notes.into_iter().map(|c| c.note).collect()
}

/// Stage 1: Reject near-silent room-noise hallucinations, unconfirmed frame ghosts, and micro-blips.
pub(crate) fn filter_silence_and_frame_ghosts(
    notes: Vec<DecodedPianoNote>,
    min_local_rms_ratio: f32,
) -> Vec<DecodedPianoNote> {
    notes
        .into_iter()
        .filter(|c| {
            if min_local_rms_ratio > 0.0 && c.local_rms_ratio < min_local_rms_ratio {
                return false;
            }
            // Reject candidate notes without sustained neural frame support during their first 500ms.
            if c.early_frame_mean < 0.48 {
                return false;
            }
            // Reject faint decaying tail hallucinations unless backed by a rock-solid hammer onset
            // (preserving genuine 3–6s sustain-pedal notes whose tail naturally decays).
            if c.full_frame_mean < 0.34 && c.onset_peak < 0.85 {
                return false;
            }
            // Reject ultra-short micro-blips (< 75ms) unless crisply struck with high confidence.
            let dur_ms = c.note.end_time_ms.saturating_sub(c.note.start_time_ms);
            if dur_ms < 75
                && !(c.onset_peak >= 0.78 && c.early_frame_mean >= 0.78 && c.note.velocity >= 0.55)
            {
                return false;
            }
            true
        })
        .collect()
}

/// Stage 2: Merge phantom same-pitch continuations caused by vocal-separation mask pumping,
/// preserving genuine piano re-strikes (repeated chord downbeats, tremolos, swung bass pickups).
pub(crate) fn merge_mask_pump_stutters_enriched(
    mut notes: Vec<DecodedPianoNote>,
) -> Vec<DecodedPianoNote> {
    if notes.is_empty() {
        return notes;
    }
    notes.sort_by_key(|c| (c.note.start_time_ms, c.note.pitch));

    let snapshot: Vec<(u8, u64, f32)> = notes
        .iter()
        .map(|c| (c.note.pitch, c.note.start_time_ms, c.onset_peak))
        .collect();

    let mut merged: Vec<DecodedPianoNote> = Vec::with_capacity(notes.len());
    for cand in notes {
        let dur_ms = cand.note.end_time_ms.saturating_sub(cand.note.start_time_ms);
        let mut merged_into_prev = false;

        if let Some(prev) = merged
            .iter_mut()
            .rev()
            .take(20)
            .find(|p| p.note.pitch == cand.note.pitch)
        {
            let gap_ms = cand.note.start_time_ms.saturating_sub(prev.note.end_time_ms);
            let ioi_ms = cand.note.start_time_ms.saturating_sub(prev.note.start_time_ms);

            // Examine near-touching same-pitch continuations (gap <= 55ms).
            if gap_ms <= 55 {
                let has_chord_downbeat = ioi_ms >= 280
                    && snapshot.iter().any(|&(p, t, pk)| {
                        p != cand.note.pitch
                            && t.abs_diff(cand.note.start_time_ms) <= 35
                            && pk >= 0.72
                    });

                let is_real_restrike = (has_chord_downbeat
                    && cand.onset_peak >= 0.44
                    && cand.note.velocity >= 0.42
                    && dur_ms >= 150)
                    || (cand.onset_peak >= 0.62
                        && cand.attack_ratio >= 1.25
                        && ioi_ms >= 140)
                    || (cand.onset_peak >= 0.64
                        && ioi_ms >= 300
                        && dur_ms >= 220
                        && cand.note.velocity >= 0.34)
                    || (cand.onset_peak >= 0.76
                        && cand.early_frame_mean >= 0.85
                        && ioi_ms >= 115
                        && cand.note.velocity >= 0.30);

                if !is_real_restrike {
                    prev.note.end_time_ms = prev.note.end_time_ms.max(cand.note.end_time_ms);
                    prev.note.velocity = prev.note.velocity.max(cand.note.velocity);
                    merged_into_prev = true;
                }
            }
        }

        if !merged_into_prev {
            merged.push(cand);
        }
    }

    merged
}

/// Stage 3: Reject weak borderline neural onsets (`onset_peak < 0.56`) while protecting
/// genuine chord-change inner/bass voices and smooth sustained legato/melody notes.
pub(crate) fn filter_weak_neural_onsets(notes: Vec<DecodedPianoNote>) -> Vec<DecodedPianoNote> {
    if notes.is_empty() {
        return notes;
    }

    let snapshot: Vec<(u8, u64, f32)> = notes
        .iter()
        .map(|c| (c.note.pitch, c.note.start_time_ms, c.onset_peak))
        .collect();

    notes
        .into_iter()
        .filter(|c| {
            if c.onset_peak >= 0.56 {
                return true;
            }
            let dur_ms = c.note.end_time_ms.saturating_sub(c.note.start_time_ms);

            // Smooth sustained legato / melody note backed by strong neural frame confidence.
            if c.onset_peak >= 0.46
                && c.early_frame_mean >= 0.85
                && c.note.velocity >= 0.34
                && dur_ms >= 220
            {
                return true;
            }

            // Genuine chord inner/bass/top voice struck together with >= 1 strong chord sibling.
            if c.onset_peak >= 0.40
                && c.early_frame_mean >= 0.62
                && c.note.velocity >= 0.45
                && dur_ms >= 180
            {
                let strong_siblings = snapshot
                    .iter()
                    .filter(|&&(p, t, pk)| {
                        p != c.note.pitch && t.abs_diff(c.note.start_time_ms) <= 35 && pk >= 0.72
                    })
                    .count();
                if strong_siblings >= 1 {
                    return true;
                }
            }

            false
        })
        .collect()
}

/// Stage 4: Suppress simultaneous exact-octave (`+12`) overtone ghosts and sub-octave (`-12`)
/// ghosts that clearly lack independent neural + harmonic evidence.
///
/// Deliberately NEVER suppresses `+19` (chord fifths like `C2+G3`, `G2+D4`, `F2+C4`) or `+24`
/// (double-octaves) or crisp played octaves (`onset_peak >= 0.68`).
pub(crate) fn suppress_piano_harmonic_ghosts(
    notes: Vec<DecodedPianoNote>,
) -> Vec<DecodedPianoNote> {
    if notes.len() < 2 {
        return notes;
    }

    let mut keep = vec![true; notes.len()];
    for i in 0..notes.len() {
        let a = &notes[i];
        for (j, b) in notes.iter().enumerate() {
            if i == j || a.note.start_time_ms.abs_diff(b.note.start_time_ms) > 35 {
                continue;
            }

            // Upper octave overtone ghost (+12 above `b`) with weak neural confidence & weak own 2f0.
            if a.note.pitch > b.note.pitch && (a.note.pitch - b.note.pitch) == 12 {
                let clearly_weak_ghost = a.onset_peak < 0.68
                    && a.onset_peak + 0.18 < b.onset_peak
                    && a.full_frame_mean < 0.68;
                let lacks_own_overtone = (a.mag_piano > 1e-4 && a.mag_2f0 < a.mag_piano * 0.25)
                    || a.full_frame_mean < 0.50;
                if clearly_weak_ghost && lacks_own_overtone {
                    keep[i] = false;
                    break;
                }
            }

            // Sub-octave ghost (-12 below a much stronger note `b`).
            if b.note.pitch > a.note.pitch && (b.note.pitch - a.note.pitch) == 12 {
                if a.onset_peak < 0.60
                    && a.early_frame_mean < 0.52
                    && a.onset_peak + 0.18 < b.onset_peak
                    && a.mag_piano < b.mag_piano * 0.30
                {
                    keep[i] = false;
                    break;
                }
            }
        }
    }

    notes
        .into_iter()
        .enumerate()
        .filter_map(|(idx, c)| keep[idx].then_some(c))
        .collect()
}

/// Stage 5: Chord-aware cross-stem vocal-bleed rejection comparing `Stem::Other` vs `Stem::Vocals`.
///
/// Protects real piano chord tones struck in unison with the singer (`>= 1` strong simultaneous
/// sibling + clear onset/frame/velocity), while cleanly rejecting isolated or low-confidence
/// vocal-melody leaks.
pub(crate) fn filter_vocal_bleed_enriched(
    notes: Vec<DecodedPianoNote>,
    piano_audio: &AudioData,
    vocals_audio: Option<&AudioData>,
) -> Vec<DecodedPianoNote> {
    let Some(vocals) = vocals_audio else {
        return notes;
    };
    if notes.is_empty()
        || piano_audio.samples.is_empty()
        || vocals.samples.is_empty()
        || piano_audio.sample_rate == 0
        || vocals.sample_rate == 0
    {
        return notes;
    }

    let snapshot: Vec<(u8, u64, f32)> = notes
        .iter()
        .map(|c| (c.note.pitch, c.note.start_time_ms, c.onset_peak))
        .collect();
    let v_sr = vocals.sample_rate as f32;
    let v_len = vocals.samples.len();

    notes
        .into_iter()
        .filter(|c| {
            let f0 = midi_to_hz(c.note.pitch);
            if !(75.0..=1250.0).contains(&f0) {
                return true;
            }

            let probe_ms = c
                .note
                .end_time_ms
                .saturating_sub(c.note.start_time_ms)
                .clamp(70, 150);
            let v0 = (((c.note.start_time_ms as f64 / 1000.0) * v_sr as f64) as usize).min(v_len);
            let v1 = ((((c.note.start_time_ms + probe_ms) as f64 / 1000.0) * v_sr as f64) as usize)
                .min(v_len)
                .max(v0);
            let v_seg = &vocals.samples[v0..v1];
            if v_seg.len() < 32 {
                return true;
            }

            let mag_vocals = goertzel_peak_mag(v_seg, v_sr, f0)
                .max(goertzel_peak_mag(v_seg, v_sr, f0 * 0.985))
                .max(goertzel_peak_mag(v_seg, v_sr, f0 * 1.015));

            if mag_vocals < 0.006 {
                return true;
            }

            let strong_chord_siblings = snapshot
                .iter()
                .filter(|&&(p, t, pk)| {
                    p != c.note.pitch && t.abs_diff(c.note.start_time_ms) <= 35 && pk >= 0.72
                })
                .count();

            // Protect genuine piano chord notes struck in unison with the singer.
            let is_strong_chord_tone = strong_chord_siblings >= 1
                && c.onset_peak >= 0.66
                && c.early_frame_mean >= 0.62
                && c.note.velocity >= 0.48;

            if is_strong_chord_tone {
                return !(mag_vocals > c.mag_piano * 6.0 && c.onset_peak < 0.74);
            }

            // Isolated or weak-onset candidate dominated by the vocal stem -> vocal bleed.
            mag_vocals <= c.mag_piano * 1.35
        })
        .collect()
}

/// Stage 6: Drop stray isolated short, weak micro-ghosts (no simultaneous chord sibling within
/// ±40ms, short duration, weak velocity/onset). Genuine fast pickups (e.g. swung 16th bass
/// pickups) have solid velocity (`>= 0.45`) or crisp high-confidence onset (`>= 0.84`) and stay.
pub(crate) fn filter_stray_micro_ghosts(notes: Vec<DecodedPianoNote>) -> Vec<DecodedPianoNote> {
    if notes.is_empty() {
        return notes;
    }

    let times: Vec<(u8, u64)> = notes
        .iter()
        .map(|c| (c.note.pitch, c.note.start_time_ms))
        .collect();

    notes
        .into_iter()
        .filter(|c| {
            let dur_ms = c.note.end_time_ms.saturating_sub(c.note.start_time_ms);
            if dur_ms >= 190 {
                return true;
            }
            if c.note.velocity >= 0.45 {
                return true;
            }
            if c.note.velocity >= 0.36
                && c.onset_peak >= 0.84
                && c.early_frame_mean >= 0.90
            {
                return true;
            }
            let has_sibling = times
                .iter()
                .any(|&(p, t)| p != c.note.pitch && t.abs_diff(c.note.start_time_ms) <= 40);
            has_sibling
        })
        .collect()
}

/// Merge false same-pitch re-triggers created when vocal separation causes brief amplitude
/// ripples inside a sustained piano chord, and drop ultra-short low-velocity micro-blips.
///
/// Genuine piano re-strikes (repeated chords, tremolos, arpeggios) show a clear acoustic
/// energy rise at `f0` across the onset boundary and are preserved cleanly.
#[allow(dead_code)]
pub fn merge_mask_pump_stutters(mut notes: Vec<NoteEvent>, audio: &AudioData) -> Vec<NoteEvent> {
    if notes.is_empty() {
        return notes;
    }
    notes.sort_by_key(|n| (n.start_time_ms, n.pitch));

    let sr = audio.sample_rate as f32;
    let has_audio = !audio.samples.is_empty() && audio.sample_rate >= 8_000;

    let mut merged: Vec<NoteEvent> = Vec::with_capacity(notes.len());
    for note in notes {
        let dur_ms = note.end_time_ms.saturating_sub(note.start_time_ms);
        // Drop isolated ultra-short micro-blips (< 65ms) unless struck crisply forte.
        if dur_ms < 65 && note.velocity < 0.62 {
            continue;
        }

        let mut merged_into_prev = false;
        if let Some(prev) = merged
            .iter_mut()
            .rev()
            .take(18)
            .find(|p| p.pitch == note.pitch)
        {
            let gap_ms = note.start_time_ms.saturating_sub(prev.end_time_ms);
            let ioi_ms = note.start_time_ms.saturating_sub(prev.start_time_ms);

            // Only examine near-touching same-pitch continuations (gap <= 45ms).
            if gap_ms <= 45 {
                let attack_ratio = if has_audio {
                    measure_f0_attack_ratio(audio, sr, note.pitch, note.start_time_ms)
                } else {
                    1.0
                };

                // A genuine piano re-strike either shows a crisp narrowband attack jump (>= 1.35x)
                // or is a full musical beat re-strike (>= 320ms IOI, >= 240ms sustained, vel >= 0.42).
                let is_real_restrike = (attack_ratio >= 1.35 && ioi_ms >= 150)
                    || (ioi_ms >= 320 && dur_ms >= 240 && note.velocity >= 0.42);

                if !is_real_restrike
                    && (ioi_ms < 230 || (dur_ms < 210 && note.velocity <= prev.velocity * 0.92))
                {
                    prev.end_time_ms = prev.end_time_ms.max(note.end_time_ms);
                    prev.velocity = prev.velocity.max(note.velocity);
                    merged_into_prev = true;
                }
            }
        }

        if !merged_into_prev {
            merged.push(note);
        }
    }

    merged
}

/// Ratio of narrowband `f0` energy right after `onset_ms` (`[0..75ms]`) vs right before (`[-75..-5ms]`).
fn measure_f0_attack_ratio(audio: &AudioData, sr: f32, pitch: u8, onset_ms: u64) -> f32 {
    let f0 = midi_to_hz(pitch);
    let n = audio.samples.len();
    let idx = ((onset_ms as f64 / 1000.0) * sr as f64) as usize;
    let win = ((0.075 * sr) as usize).max(64);

    let pre_end = idx.saturating_sub(((0.005 * sr) as usize).min(idx)).min(n);
    let pre_start = pre_end.saturating_sub(win);
    let post_start = idx.min(n);
    let post_end = (post_start + win).min(n);

    if pre_end.saturating_sub(pre_start) < 32 || post_end.saturating_sub(post_start) < 32 {
        return 2.0;
    }

    let mag_pre = goertzel_peak_mag(&audio.samples[pre_start..pre_end], sr, f0);
    let mag_post = goertzel_peak_mag(&audio.samples[post_start..post_end], sr, f0);
    if mag_pre < 1e-4 {
        2.0
    } else {
        mag_post / mag_pre
    }
}

/// Reject residual vocal-melody bleed notes by comparing narrowband `f0` energy in the
/// isolated piano stem (`Stem::Other`) against the time-aligned `Stem::Vocals` stem.
///
/// Only drops notes where the vocal stem strongly dominates the piano stem at that exact
/// pitch (checking ±25 cents for singing vibrato), preserving real piano chords even under
/// loud lead vocals.
pub fn filter_vocal_bleed(
    notes: Vec<NoteEvent>,
    piano_audio: &AudioData,
    vocals_audio: Option<&AudioData>,
) -> Vec<NoteEvent> {
    let Some(vocals) = vocals_audio else {
        return notes;
    };
    if notes.is_empty()
        || piano_audio.samples.is_empty()
        || vocals.samples.is_empty()
        || piano_audio.sample_rate == 0
        || vocals.sample_rate == 0
    {
        return notes;
    }

    let p_sr = piano_audio.sample_rate as f32;
    let v_sr = vocals.sample_rate as f32;

    notes
        .into_iter()
        .filter(|n| {
            let f0 = midi_to_hz(n.pitch);
            // Singing voice fundamentals sit in ~80–1250 Hz (E2–D#6).
            if !(75.0..=1250.0).contains(&f0) {
                return true;
            }

            let probe_ms = n.end_time_ms.saturating_sub(n.start_time_ms).clamp(70, 150);
            let p0 = ((n.start_time_ms as f64 / 1000.0) * p_sr as f64) as usize;
            let p1 = (((n.start_time_ms + probe_ms) as f64 / 1000.0) * p_sr as f64) as usize;
            let p_len = piano_audio.samples.len();
            let p_seg = &piano_audio.samples[p0.min(p_len)..p1.min(p_len).max(p0.min(p_len))];

            let v0 = ((n.start_time_ms as f64 / 1000.0) * v_sr as f64) as usize;
            let v1 = (((n.start_time_ms + probe_ms) as f64 / 1000.0) * v_sr as f64) as usize;
            let v_len = vocals.samples.len();
            let v_seg = &vocals.samples[v0.min(v_len)..v1.min(v_len).max(v0.min(v_len))];

            if p_seg.len() < 32 || v_seg.len() < 32 {
                return true;
            }

            let mag_piano = goertzel_peak_mag(p_seg, p_sr, f0);
            let mag_vocals = goertzel_peak_mag(v_seg, v_sr, f0)
                .max(goertzel_peak_mag(v_seg, v_sr, f0 * 0.985))
                .max(goertzel_peak_mag(v_seg, v_sr, f0 * 1.015));

            if mag_vocals < 0.008 {
                return true;
            }

            // Overwhelming vocal dominance at this pitch -> vocal bleed.
            if mag_vocals > mag_piano * 1.85 {
                return false;
            }
            // Clear vocal dominance without a strong piano hammer strike -> vocal bleed.
            if mag_vocals > mag_piano * 1.25 && n.velocity < 0.58 {
                return false;
            }
            true
        })
        .collect()
}

/// Drop candidate notes whose local onset window RMS is below `min_local_rms_ratio` of the
/// track's 90th-percentile RMS (prevents room noise, footsteps, or fades from spawning ghosts).
#[allow(dead_code)]
pub fn filter_silent_notes(
    notes: Vec<NoteEvent>,
    audio: &AudioData,
    min_local_rms_ratio: f32,
) -> Vec<NoteEvent> {
    if notes.is_empty() || min_local_rms_ratio <= 0.0 || audio.samples.is_empty() || audio.sample_rate == 0 {
        return notes;
    }
    let ref_rms = track_reference_rms(audio);
    if ref_rms <= 1e-5 {
        return Vec::new();
    }
    let sr = audio.sample_rate as f64;
    let floor = ref_rms * min_local_rms_ratio;

    notes
        .into_iter()
        .filter(|n| {
            let s0 = ((n.start_time_ms as f64 / 1000.0) * sr) as usize;
            let s0 = s0.min(audio.samples.len());
            let probe_ms = (n.end_time_ms.saturating_sub(n.start_time_ms)).clamp(60, 140);
            let s1 = (((n.start_time_ms + probe_ms) as f64 / 1000.0) * sr) as usize;
            let s1 = s1.min(audio.samples.len()).max(s0);
            let seg = &audio.samples[s0..s1];
            if seg.is_empty() {
                return false;
            }
            let sum_sq: f32 = seg
                .iter()
                .map(|&x| if x.is_finite() { x * x } else { 0.0 })
                .sum();
            let local_rms = (sum_sq / seg.len() as f32).sqrt();
            local_rms >= floor
        })
        .collect()
}

/// Reassemble 50%-overlapped 10-second segment predictions into one continuous frame matrix,
/// matching Kong et al.'s `PianoTranscription.deframe`.
pub fn deframe(
    segments: &[Vec<f32>],
    seg_frames: usize,
    cols: usize,
    max_frames: usize,
) -> Vec<f32> {
    if segments.is_empty() || seg_frames == 0 || cols == 0 {
        return Vec::new();
    }
    if segments.len() == 1 {
        let take_frames = seg_frames.min(max_frames);
        return segments[0][..take_frames * cols].to_vec();
    }

    // Drop the trailing center-padded frame (1001 -> 1000, divisible by 4).
    let usable = if seg_frames > 1 {
        seg_frames - 1
    } else {
        seg_frames
    };
    let q1 = usable / 4;
    let q3 = (usable * 3) / 4;

    let mut out = Vec::with_capacity(max_frames.min(usable * segments.len()) * cols);

    // First segment: [0..q3]
    out.extend_from_slice(&segments[0][..q3 * cols]);
    // Middle segments: [q1..q3]
    for seg in &segments[1..segments.len() - 1] {
        out.extend_from_slice(&seg[q1 * cols..q3 * cols]);
    }
    // Last segment: [q1..usable]
    let last = segments.last().unwrap();
    out.extend_from_slice(&last[q1 * cols..usable * cols]);

    let max_elems = max_frames * cols;
    if out.len() > max_elems {
        out.truncate(max_elems);
    }
    out
}

fn is_monotonic_neighbour(x: &[f32], n: usize, neighbour: usize) -> bool {
    for i in 0..neighbour {
        if x[n - i] < x[n - i - 1] {
            return false;
        }
        if x[n + i] < x[n + i + 1] {
            return false;
        }
    }
    true
}

/// Binarize a 1-D regression curve into local peaks + sub-frame shifts (Section III-D of Kong et al.).
fn binarize_regression_column(
    x: &[f32],
    threshold: f32,
    neighbour: usize,
) -> (Vec<bool>, Vec<f32>) {
    let n_frames = x.len();
    let mut binary = vec![false; n_frames];
    let mut shifts = vec![0.0_f32; n_frames];

    if n_frames <= neighbour * 2 {
        return (binary, shifts);
    }

    for n in neighbour..(n_frames - neighbour) {
        if x[n] > threshold && is_monotonic_neighbour(x, n, neighbour) {
            binary[n] = true;
            let shift = if x[n - 1] > x[n + 1] {
                let denom = x[n] - x[n + 1];
                if denom.abs() > 1e-6 {
                    (x[n + 1] - x[n - 1]) / denom * 0.5
                } else {
                    0.0
                }
            } else {
                let denom = x[n] - x[n - 1];
                if denom.abs() > 1e-6 {
                    (x[n + 1] - x[n - 1]) / denom * 0.5
                } else {
                    0.0
                }
            };
            shifts[n] = shift.clamp(-0.5, 0.5);
        }
    }

    (binary, shifts)
}

/// Convert deframed ByteDance regression outputs into discrete [`NoteEvent`]s.
#[allow(dead_code)]
pub fn decode_notes_regression(
    reg_onset: &[f32],
    reg_offset: &[f32],
    frame: &[f32],
    velocity: &[f32],
    n_frames: usize,
    config: PianoOnnxConfig,
) -> Vec<NoteEvent> {
    decode_enriched_notes_regression(reg_onset, reg_offset, frame, velocity, n_frames, config)
        .into_iter()
        .map(|c| c.note)
        .collect()
}

/// Convert deframed ByteDance regression outputs into [`DecodedPianoNote`]s while preserving
/// exact per-note neural confidences (`onset_peak`, `early_frame_mean`, `full_frame_mean`).
pub(crate) fn decode_enriched_notes_regression(
    reg_onset: &[f32],
    reg_offset: &[f32],
    frame: &[f32],
    velocity: &[f32],
    n_frames: usize,
    config: PianoOnnxConfig,
) -> Vec<DecodedPianoNote> {
    let mut notes = Vec::new();
    if n_frames == 0 {
        return notes;
    }

    let mut onset_col = vec![0.0_f32; n_frames];
    let mut offset_col = vec![0.0_f32; n_frames];
    let mut frame_col = vec![0.0_f32; n_frames];
    let mut vel_col = vec![0.0_f32; n_frames];

    for key in 0..NUM_CLASSES {
        for t in 0..n_frames {
            let idx = t * NUM_CLASSES + key;
            onset_col[t] = reg_onset[idx];
            offset_col[t] = reg_offset[idx];
            frame_col[t] = frame[idx];
            vel_col[t] = velocity[idx];
        }

        let (onset_bin, onset_shift) =
            binarize_regression_column(&onset_col, config.onset_threshold, 2);
        let (offset_bin, offset_shift) =
            binarize_regression_column(&offset_col, config.offset_threshold, 4);

        let pitch = PIANO_MIN_MIDI + key as u8;
        let mut bgn: Option<usize> = None;
        let mut frame_disappear: Option<usize> = None;
        let mut offset_occur: Option<usize> = None;

        for i in 0..n_frames {
            if onset_bin[i] {
                if let Some(prev_bgn) = bgn {
                    let fin = i.saturating_sub(1);
                    push_decoded_note(
                        &mut notes,
                        pitch,
                        prev_bgn,
                        fin,
                        onset_shift[prev_bgn],
                        0.0,
                        vel_col[prev_bgn],
                        &onset_col,
                        &frame_col,
                        config,
                    );
                    frame_disappear = None;
                    offset_occur = None;
                }
                bgn = Some(i);
            }

            if let Some(cur_bgn) = bgn {
                if i > cur_bgn {
                    if frame_col[i] <= config.frame_threshold && frame_disappear.is_none() {
                        frame_disappear = Some(i);
                    }
                    if offset_bin[i] && offset_occur.is_none() {
                        offset_occur = Some(i);
                    }

                    if let Some(fd) = frame_disappear {
                        let fin = match offset_occur {
                            Some(oo) if oo.saturating_sub(cur_bgn) > fd.saturating_sub(oo) => oo,
                            _ => fd,
                        };
                        push_decoded_note(
                            &mut notes,
                            pitch,
                            cur_bgn,
                            fin,
                            onset_shift[cur_bgn],
                            offset_shift[fin],
                            vel_col[cur_bgn],
                            &onset_col,
                            &frame_col,
                            config,
                        );
                        bgn = None;
                        frame_disappear = None;
                        offset_occur = None;
                    } else if i - cur_bgn >= 600 || i + 1 == n_frames {
                        push_decoded_note(
                            &mut notes,
                            pitch,
                            cur_bgn,
                            i,
                            onset_shift[cur_bgn],
                            offset_shift[i],
                            vel_col[cur_bgn],
                            &onset_col,
                            &frame_col,
                            config,
                        );
                        bgn = None;
                        frame_disappear = None;
                        offset_occur = None;
                    }
                }
            }
        }
    }

    notes.sort_by_key(|c| (c.note.start_time_ms, c.note.pitch));
    notes
}

#[allow(clippy::too_many_arguments)]
fn push_decoded_note(
    notes: &mut Vec<DecodedPianoNote>,
    pitch: u8,
    bgn: usize,
    fin: usize,
    bgn_shift: f32,
    fin_shift: f32,
    vel: f32,
    onset_col: &[f32],
    frame_col: &[f32],
    config: PianoOnnxConfig,
) {
    let vel = if vel.is_finite() {
        vel.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if vel < config.min_velocity {
        return;
    }
    let start_s = ((bgn as f64 + bgn_shift as f64) / FRAMES_PER_SECOND).max(0.0);
    let end_s = ((fin as f64 + fin_shift as f64) / FRAMES_PER_SECOND).max(start_s);
    let start_ms = (start_s * 1000.0).round() as u64;
    let end_ms = ((end_s * 1000.0).round() as u64).max(start_ms + config.min_duration_ms);
    if end_ms.saturating_sub(start_ms) < config.min_duration_ms {
        return;
    }

    let n_frames = onset_col.len();
    let f0 = bgn.min(n_frames.saturating_sub(1));
    let f1 = fin.clamp(f0 + 1, n_frames);
    let early_end = (f0 + 50).min(f1); // First 500ms at 100 fps

    let mut onset_peak = 0.0_f32;
    let pk_lo = f0.saturating_sub(2);
    let pk_hi = (f0 + 2).min(n_frames.saturating_sub(1));
    for &v in &onset_col[pk_lo..=pk_hi] {
        if v.is_finite() {
            onset_peak = onset_peak.max(v);
        }
    }

    let early_frame_mean = frame_col[f0..early_end]
        .iter()
        .filter(|v| v.is_finite())
        .sum::<f32>()
        / (early_end - f0).max(1) as f32;

    let full_frame_mean = frame_col[f0..f1]
        .iter()
        .filter(|v| v.is_finite())
        .sum::<f32>()
        / (f1 - f0).max(1) as f32;

    notes.push(DecodedPianoNote {
        note: NoteEvent {
            pitch,
            start_time_ms: start_ms,
            end_time_ms: end_ms,
            velocity: vel,
        },
        onset_peak,
        early_frame_mean,
        full_frame_mean,
        local_rms_ratio: 1.0,
        mag_piano: 0.0,
        mag_2f0: 0.0,
        attack_ratio: 2.0,
    });
}

/// Convert deframed ByteDance sustain-pedal predictions into [`PedalEvent`] intervals.
pub fn decode_pedals_regression(
    pedal_frame: &[f32],
    reg_pedal_offset: &[f32],
    n_frames: usize,
    pedal_offset_threshold: f32,
) -> Vec<PedalEvent> {
    let mut pedals = Vec::new();
    if n_frames < 12 || pedal_frame.len() < n_frames || reg_pedal_offset.len() < n_frames {
        return pedals;
    }

    let frame_threshold = 0.5_f32;
    let (offset_bin, offset_shift) =
        binarize_regression_column(&reg_pedal_offset[..n_frames], pedal_offset_threshold, 4);

    let mut bgn: Option<usize> = None;
    let mut frame_disappear: Option<usize> = None;
    let mut offset_occur: Option<usize> = None;

    for i in 1..n_frames {
        if pedal_frame[i] >= frame_threshold
            && pedal_frame[i] > pedal_frame[i - 1]
            && bgn.is_none()
        {
            bgn = Some(i);
        }

        if let Some(cur_bgn) = bgn {
            if i > cur_bgn {
                if pedal_frame[i] <= frame_threshold && frame_disappear.is_none() {
                    frame_disappear = Some(i);
                }
                if offset_bin[i] && offset_occur.is_none() {
                    offset_occur = Some(i);
                }

                let finish = if let Some(oo) = offset_occur {
                    Some(oo)
                } else if let Some(fd) = frame_disappear {
                    if i.saturating_sub(fd) >= 10 {
                        Some(fd)
                    } else {
                        None
                    }
                } else if i + 1 == n_frames {
                    Some(i)
                } else {
                    None
                };

                if let Some(fin) = finish {
                    let start_ms = ((cur_bgn as f64 / FRAMES_PER_SECOND) * 1000.0).round() as u64;
                    let end_ms = (((fin as f64 + offset_shift[fin] as f64) / FRAMES_PER_SECOND)
                        * 1000.0)
                        .round()
                        .max(start_ms as f64) as u64;
                    pedals.push(PedalEvent {
                        start_time_ms: start_ms,
                        end_time_ms: end_ms,
                    });
                    bgn = None;
                    frame_disappear = None;
                    offset_occur = None;
                }
            }
        }
    }

    pedals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deframe_stitches_overlapping_segments_with_exact_kong_boundaries() {
        // 3 segments, each 9 frames (8 usable + 1 center frame), 1 column.
        let seg0: Vec<f32> = (0..9).map(|i| i as f32).collect();
        let seg1: Vec<f32> = (0..9).map(|i| 100.0 + i as f32).collect();
        let seg2: Vec<f32> = (0..9).map(|i| 200.0 + i as f32).collect();

        // usable = 8, q1 = 2, q3 = 6
        // seg0[0..6] (6) + seg1[2..6] (4) + seg2[2..8] (6) = 16 frames
        let stitched = deframe(&[seg0, seg1, seg2], 9, 1, 16);
        assert_eq!(stitched.len(), 16);
        assert_eq!(&stitched[0..6], &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(&stitched[6..10], &[102.0, 103.0, 104.0, 105.0]);
        assert_eq!(&stitched[10..16], &[202.0, 203.0, 204.0, 205.0, 206.0, 207.0]);
    }

    #[test]
    fn regression_decoder_extracts_exact_onset_offset_and_velocity() {
        let n_frames = 120;
        let mut reg_onset = vec![0.0_f32; n_frames * NUM_CLASSES];
        let mut reg_offset = vec![0.0_f32; n_frames * NUM_CLASSES];
        let mut frame = vec![0.0_f32; n_frames * NUM_CLASSES];
        let mut velocity = vec![0.0_f32; n_frames * NUM_CLASSES];

        let key = (60 - PIANO_MIN_MIDI) as usize; // C4
        // Triangular onset peak centered at frame 20 (200ms)
        let onset_vals = [(18, 0.1), (19, 0.5), (20, 0.9), (21, 0.5), (22, 0.1)];
        for (t, v) in onset_vals {
            reg_onset[t * NUM_CLASSES + key] = v;
        }
        for t in 20..70 {
            frame[t * NUM_CLASSES + key] = 0.85;
            velocity[t * NUM_CLASSES + key] = 0.72;
        }
        // Triangular offset peak centered at frame 68 (680ms)
        for d in -4i32..=4 {
            let t = (68 + d) as usize;
            reg_offset[t * NUM_CLASSES + key] = 0.85 - 0.15 * d.abs() as f32;
        }

        let notes = decode_notes_regression(
            &reg_onset,
            &reg_offset,
            &frame,
            &velocity,
            n_frames,
            PianoOnnxConfig::default(),
        );
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].pitch, 60);
        assert_eq!(notes[0].start_time_ms, 200);
        assert_eq!(notes[0].end_time_ms, 680);
        assert!((notes[0].velocity - 0.72).abs() < 0.01);
    }

    #[test]
    fn filter_silent_notes_drops_room_noise_but_keeps_real_notes() {
        let sr = 16_000u32;
        let mut samples = vec![0.0005_f32; sr as usize * 3]; // 3 seconds of room floor
        // Strong real piano note at 1.0..2.0s
        for i in (sr as usize)..(sr as usize * 2) {
            let t = i as f32 / sr as f32;
            samples[i] = 0.25 * (std::f32::consts::TAU * 440.0 * t).sin();
        }
        let audio = AudioData {
            samples,
            sample_rate: sr,
            duration_secs: 3.0,
        };
        let notes = vec![
            NoteEvent {
                pitch: 69,
                start_time_ms: 1000,
                end_time_ms: 1900,
                velocity: 0.7,
            },
            NoteEvent {
                pitch: 72,
                start_time_ms: 2500, // during room floor / footsteps silence
                end_time_ms: 2700,
                velocity: 0.2,
            },
        ];

        let kept = filter_silent_notes(notes, &audio, 0.035);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].pitch, 69);
    }

    #[test]
    fn merge_mask_pump_stutters_merges_weak_dips_and_drops_micro_blips() {
        // Steady sustained C4 tone (no fresh hammer jump at 510ms).
        let sr = 44_100u32;
        let samples: Vec<f32> = (0..sr as usize)
            .map(|i| 0.25 * (std::f32::consts::TAU * 261.63 * (i as f32 / sr as f32)).sin())
            .collect();
        let audio = AudioData {
            samples,
            sample_rate: sr,
            duration_secs: 1.0,
        };
        let notes = vec![
            NoteEvent { pitch: 60, start_time_ms: 100, end_time_ms: 500, velocity: 0.60 },
            NoteEvent { pitch: 60, start_time_ms: 510, end_time_ms: 650, velocity: 0.38 }, // mask dip stutter!
            NoteEvent { pitch: 31, start_time_ms: 700, end_time_ms: 742, velocity: 0.45 }, // 42ms micro-blip!
            NoteEvent { pitch: 60, start_time_ms: 1700, end_time_ms: 3300, velocity: 0.58 }, // real chord beat re-strike!
        ];

        let merged = merge_mask_pump_stutters(notes, &audio);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].pitch, 60);
        assert_eq!(merged[0].start_time_ms, 100);
        assert_eq!(merged[0].end_time_ms, 650);
        assert_eq!(merged[1].start_time_ms, 1700);
        assert_eq!(merged[1].end_time_ms, 3300);
    }

    #[test]
    fn filter_vocal_bleed_rejects_vocal_leak_but_keeps_real_piano_notes() {
        let sr = 44_100u32;
        let n = sr as usize;
        let t = |i: usize| i as f32 / sr as f32;
        let piano_samples: Vec<f32> = (0..n)
            .map(|i| {
                0.30 * (std::f32::consts::TAU * 261.63 * t(i)).sin()
                    + 0.04 * (std::f32::consts::TAU * 440.0 * t(i)).sin()
            })
            .collect();
        let vocal_samples: Vec<f32> = (0..n)
            .map(|i| 0.40 * (std::f32::consts::TAU * 440.0 * t(i)).sin())
            .collect();
        let piano_audio = AudioData { samples: piano_samples, sample_rate: sr, duration_secs: 1.0 };
        let vocals_audio = AudioData { samples: vocal_samples, sample_rate: sr, duration_secs: 1.0 };

        let notes = vec![
            NoteEvent { pitch: 60, start_time_ms: 100, end_time_ms: 600, velocity: 0.70 },
            NoteEvent { pitch: 69, start_time_ms: 100, end_time_ms: 600, velocity: 0.45 },
        ];
        let filtered = filter_vocal_bleed(notes, &piano_audio, Some(&vocals_audio));
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].pitch, 60);
    }

    #[test]
    fn pedal_regression_decoder_extracts_sustain_intervals() {
        let n_frames = 100;
        let mut pedal_frame = vec![0.0_f32; n_frames];
        let mut pedal_offset = vec![0.0_f32; n_frames];
        for v in &mut pedal_frame[15..65] {
            *v = 0.9;
        }
        for d in -4i32..=4 {
            pedal_offset[(64 + d) as usize] = 0.8 - 0.15 * d.abs() as f32;
        }
        let pedals = decode_pedals_regression(&pedal_frame, &pedal_offset, n_frames, 0.22);
        assert_eq!(pedals.len(), 1);
        assert_eq!(pedals[0].start_time_ms, 150);
        assert_eq!(pedals[0].end_time_ms, 640);
    }

    fn make_cand(
        pitch: u8,
        start_time_ms: u64,
        end_time_ms: u64,
        velocity: f32,
        onset_peak: f32,
        early_frame_mean: f32,
        full_frame_mean: f32,
    ) -> DecodedPianoNote {
        DecodedPianoNote {
            note: NoteEvent {
                pitch,
                start_time_ms,
                end_time_ms,
                velocity,
            },
            onset_peak,
            early_frame_mean,
            full_frame_mean,
            local_rms_ratio: 0.80,
            mag_piano: 0.04,
            mag_2f0: 0.025,
            attack_ratio: 2.0,
        }
    }

    #[test]
    fn filter_silence_and_frame_ghosts_drops_unconfirmed_and_micro_blips_but_keeps_pedal_sustain() {
        let mut quiet = make_cand(60, 100, 600, 0.4, 0.85, 0.90, 0.90);
        quiet.local_rms_ratio = 0.01; // room noise

        let low_early = make_cand(76, 200, 800, 0.65, 0.68, 0.33, 0.33); // overtone ghost E5
        let micro_blip = make_cand(79, 300, 345, 0.45, 0.54, 0.60, 0.60); // 45ms blip
        let long_pedal = make_cand(69, 400, 5800, 0.76, 0.92, 0.95, 0.30); // real 5.4s pedal sustain!

        let kept = filter_silence_and_frame_ghosts(
            vec![quiet, low_early, micro_blip, long_pedal],
            0.035,
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].note.pitch, 69);
    }

    #[test]
    fn merge_mask_pump_stutters_enriched_merges_weak_dips_and_preserves_real_restrikes() {
        let first = make_cand(60, 100, 500, 0.60, 0.88, 0.95, 0.95);
        let mut stutter = make_cand(60, 510, 720, 0.42, 0.48, 0.90, 0.90);
        stutter.attack_ratio = 0.85; // mask-pump continuation
        let mut restrike = make_cand(60, 1700, 2500, 0.58, 0.86, 0.96, 0.96);
        restrike.attack_ratio = 2.4; // genuine beat re-strike

        let merged = merge_mask_pump_stutters_enriched(vec![first, stutter, restrike]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].note.start_time_ms, 100);
        assert_eq!(merged[0].note.end_time_ms, 720);
        assert_eq!(merged[1].note.start_time_ms, 1700);
    }

    #[test]
    fn filter_weak_neural_onsets_protects_chord_and_legato_but_drops_weak_bleed() {
        let chord_a = make_cand(57, 1000, 1800, 0.68, 0.88, 0.95, 0.95);
        let chord_b = make_cand(60, 1002, 1800, 0.65, 0.85, 0.95, 0.95);
        let chord_bass = make_cand(45, 1005, 1800, 0.56, 0.50, 0.80, 0.80); // real chord bass
        let legato = make_cand(70, 2000, 2600, 0.44, 0.54, 0.95, 0.95); // smooth legato grace
        let bleed = make_cand(62, 3000, 3250, 0.34, 0.46, 0.70, 0.70); // weak stray bleed

        let kept = filter_weak_neural_onsets(vec![chord_a, chord_b, chord_bass, legato, bleed]);
        let pitches: Vec<u8> = kept.iter().map(|c| c.note.pitch).collect();
        assert_eq!(pitches, vec![57, 60, 45, 70]);
    }

    #[test]
    fn suppress_piano_harmonic_ghosts_drops_overtone_but_keeps_real_played_octaves() {
        // Real A3 + ghost A4 overtone (+12, weaker onset/frame & weak own 2f0).
        let a3 = make_cand(57, 1000, 1800, 0.70, 0.90, 0.95, 0.94);
        let mut a4_ghost = make_cand(69, 1003, 1800, 0.55, 0.60, 0.60, 0.48);
        a4_ghost.mag_piano = 0.036;
        a4_ghost.mag_2f0 = 0.005;

        // Real played octave C4 + C5 (both high confidence).
        let c4 = make_cand(60, 2000, 2800, 0.70, 0.88, 0.96, 0.96);
        let c5 = make_cand(72, 2004, 2800, 0.66, 0.85, 0.95, 0.95);

        let kept = suppress_piano_harmonic_ghosts(vec![a3, a4_ghost, c4, c5]);
        let pitches: Vec<u8> = kept.iter().map(|c| c.note.pitch).collect();
        assert_eq!(pitches, vec![57, 60, 72]);
    }

    #[test]
    fn filter_vocal_bleed_enriched_protects_chord_unison_and_rejects_isolated_bleed() {
        let sr = 44_100u32;
        let n = sr as usize * 2;
        let t = |i: usize| i as f32 / sr as f32;
        // Piano plays C4 + E4 chord at 0.1..0.9s; singer sings E4 strongly across 0.1..1.9s.
        let piano_samples: Vec<f32> = (0..n)
            .map(|i| {
                if i < sr as usize {
                    0.28 * (std::f32::consts::TAU * 261.63 * t(i)).sin()
                        + 0.08 * (std::f32::consts::TAU * 329.63 * t(i)).sin()
                } else {
                    0.02 * (std::f32::consts::TAU * 329.63 * t(i)).sin()
                }
            })
            .collect();
        let vocal_samples: Vec<f32> = (0..n)
            .map(|i| 0.35 * (std::f32::consts::TAU * 329.63 * t(i)).sin())
            .collect();
        let piano_audio = AudioData { samples: piano_samples, sample_rate: sr, duration_secs: 2.0 };
        let vocals_audio = AudioData { samples: vocal_samples, sample_rate: sr, duration_secs: 2.0 };

        let mut c4_chord = make_cand(60, 100, 900, 0.70, 0.88, 0.95, 0.95);
        c4_chord.mag_piano = 0.28;
        let mut e4_chord = make_cand(64, 102, 900, 0.64, 0.84, 0.94, 0.94); // unison chord tone
        e4_chord.mag_piano = 0.08;
        let mut e4_bleed = make_cand(64, 1200, 1600, 0.42, 0.62, 0.85, 0.85); // isolated vocal bleed
        e4_bleed.mag_piano = 0.02;

        let kept = filter_vocal_bleed_enriched(
            vec![c4_chord, e4_chord, e4_bleed],
            &piano_audio,
            Some(&vocals_audio),
        );
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].note.start_time_ms, 100);
        assert_eq!(kept[1].note.start_time_ms, 102);
    }

    #[test]
    fn filter_stray_micro_ghosts_drops_isolated_weak_short_notes_but_keeps_crisp_pickups() {
        let stray = make_cand(62, 500, 640, 0.38, 0.65, 0.85, 0.85); // isolated, 140ms, weak
        let pickup = make_cand(50, 1000, 1130, 0.56, 0.88, 0.98, 0.98); // crisp swung 16th pickup!
        let chord_a = make_cand(60, 1500, 1640, 0.40, 0.68, 0.85, 0.85); // simultaneous chord sibling
        let chord_b = make_cand(64, 1505, 1900, 0.68, 0.88, 0.95, 0.95);

        let kept = filter_stray_micro_ghosts(vec![stray, pickup, chord_a, chord_b]);
        let pitches: Vec<u8> = kept.iter().map(|c| c.note.pitch).collect();
        assert_eq!(pitches, vec![50, 60, 64]);
    }

    #[test]
    fn suppress_piano_harmonic_ghosts_never_drops_chord_fifths_or_double_octaves() {
        // C2 bass + G3 fifth (+19) + C4 double-octave (+24) must ALL survive even if G3 has lower full_frame_mean.
        let c2 = make_cand(36, 1000, 2600, 0.70, 0.92, 0.97, 0.97);
        let mut g3 = make_cand(55, 1002, 1450, 0.67, 0.90, 0.78, 0.73);
        g3.mag_piano = 0.062;
        g3.mag_2f0 = 0.014;
        let c4 = make_cand(60, 1004, 1800, 0.65, 0.88, 0.90, 0.85);

        let kept = suppress_piano_harmonic_ghosts(vec![c2, g3, c4]);
        let pitches: Vec<u8> = kept.iter().map(|c| c.note.pitch).collect();
        assert_eq!(pitches, vec![36, 55, 60]);
    }

    #[test]
    fn merge_mask_pump_stutters_preserves_chord_downbeat_restrikes() {
        // Beat 3 G chord (34614ms) -> Beat 4 G chord (35430ms, gap=10ms, ioi=816ms).
        let g3_b3 = make_cand(55, 34615, 35420, 0.64, 0.88, 0.99, 0.99);
        let b3_b3 = make_cand(59, 34616, 35420, 0.59, 0.85, 0.99, 0.99);
        let d4_b3 = make_cand(62, 34614, 35420, 0.58, 0.84, 0.99, 0.99);

        let g3_b4 = make_cand(55, 35434, 35710, 0.66, 0.85, 0.99, 0.99);
        let mut b3_b4 = make_cand(59, 35430, 35620, 0.60, 0.55, 0.99, 0.99);
        b3_b4.attack_ratio = 1.1;
        let mut d4_b4 = make_cand(62, 35433, 35710, 0.55, 0.49, 0.98, 0.98);
        d4_b4.attack_ratio = 0.9;

        let merged = merge_mask_pump_stutters_enriched(vec![g3_b3, b3_b3, d4_b3, g3_b4, b3_b4, d4_b4]);
        // All 3 notes of Beat 4 must remain separate re-strikes, NOT merged into Beat 3!
        assert_eq!(merged.len(), 6);
    }

    #[test]
    #[ignore = "live end-to-end check requiring local cached piano_transcription.onnx"]
    fn verify_high_res_piano_onnx_live() {
        let model_path = model_cache_path();
        assert!(
            model_path.is_file(),
            "run ensure_model first: {}",
            model_path.display()
        );
        let sr = 16_000u32;
        let samples: Vec<f32> = (0..sr as usize * 2)
            .map(|i| {
                let t = i as f32 / sr as f32;
                let env = (-2.5 * t).exp();
                0.35 * env * (std::f32::consts::TAU * 261.63 * t).sin()
            })
            .collect();
        let audio = AudioData {
            samples,
            sample_rate: sr,
            duration_secs: 2.0,
        };
        let res = transcribe_piano_onnx_with_model_and_vocals(
            &audio,
            None,
            &model_path,
            PianoOnnxConfig::default(),
            |_, _| {},
        )
        .expect("live ONNX transcription should succeed");
        assert!(
            !res.notes.is_empty(),
            "expected at least one decoded piano note"
        );
    }
}
