//! Physics-grounded piano transcription tuning and waveform-verified refinement.
//!
//! Eliminates false positives observed on real full-band and solo piano recordings:
//! - Room-noise / silence hallucinations (via local waveform RMS gating)
//! - Sub-harmonic octave ghosts (`C3`/`G1`/`F2` below real notes, via Goertzel `m1/m2` check)
//! - Sympathetic sustain-pedal re-triggers & 0ms-gap sustain splits (via neural `onset_peak` check)
//! - Bowed strings / violin / vocal bleed (via onset strength + pitch-bend stability)
//! - Upper harmonic overtone ghosts (`+12`, `+19`, `+24` semitones)
//! - Muddy >5-note noise clusters

use std::f32::consts::TAU;

use basic_pitch::{NoteParams, Posteriorgrams};

use crate::audio::synth::midi_to_hz;
use crate::types::{AudioData, NoteEvent, PIANO_MAX_MIDI, PIANO_MIN_MIDI};

/// Candidate note enriched with neural onset activation and real-waveform spectral evidence.
#[derive(Debug, Clone)]
pub struct EnrichedNote {
    pub pitch: u8,
    pub start_time_ms: u64,
    pub end_time_ms: u64,
    pub velocity: f32,
    /// Peak Basic Pitch neural onset activation around `start_frame` (`0.0..=1.0`).
    pub onset_peak: f32,
    /// Optional per-frame pitch bends in 1/3-semitone bins (`bend_offset = -1` centers at 0).
    pub pitch_bends: Option<Vec<i32>>,
    /// Local audio RMS at note onset.
    pub local_rms: f32,
    /// Ratio of local audio RMS at note onset to the track's 90th-percentile RMS.
    pub local_rms_ratio: f32,
    /// Goertzel magnitude at fundamental frequency `f0` in the actual audio waveform.
    pub mag_f0: f32,
    /// Goertzel magnitude at 2nd harmonic `2 * f0` in the actual audio waveform.
    pub mag_2f0: f32,
}

impl EnrichedNote {
    fn to_note_event(&self) -> NoteEvent {
        NoteEvent {
            pitch: self.pitch,
            start_time_ms: self.start_time_ms,
            end_time_ms: self.end_time_ms.max(self.start_time_ms),
            velocity: if self.velocity.is_finite() {
                self.velocity.clamp(0.0, 1.0)
            } else {
                0.0
            },
        }
    }
}

/// Piano-tuned Basic Pitch decoding parameters.
///
/// Uses `infer_onsets = false` and `melodia_trick = false` so Basic Pitch relies on genuine
/// neural onset detections instead of hallucinating notes from reverb/strings/sustain ripples.
/// `minimum_note_length_ms = 85.0` preserves fast piano arpeggios when backed by strong onsets.
pub fn piano_note_params() -> NoteParams {
    NoteParams {
        onset_threshold: 0.48,
        frame_threshold: 0.32,
        minimum_note_length_ms: 85.0,
        minimum_frequency: Some(27.5),
        maximum_frequency: Some(4186.0),
        infer_onsets: false,
        melodia_trick: false,
        include_pitch_bends: true,
        energy_tolerance: 9,
        bend_offset: -1,
    }
}

/// Slightly more sensitive fallback parameters for very quiet solo piano recordings.
pub fn soft_piano_note_params() -> NoteParams {
    NoteParams {
        onset_threshold: 0.40,
        frame_threshold: 0.25,
        minimum_note_length_ms: 85.0,
        minimum_frequency: Some(27.5),
        maximum_frequency: Some(4186.0),
        infer_onsets: true,
        melodia_trick: true,
        include_pitch_bends: true,
        energy_tolerance: 10,
        bend_offset: -1,
    }
}

/// Compute Hann-windowed Goertzel magnitude at `freq_hz` (checking ±12 cents for slight piano detuning).
pub fn goertzel_peak_mag(samples: &[f32], sample_rate: f32, freq_hz: f32) -> f32 {
    if samples.len() < 16 || freq_hz <= 0.0 || freq_hz >= sample_rate * 0.48 {
        return 0.0;
    }
    // Check center frequency and ±12 cents to handle real acoustic piano tuning/inharmonicity.
    let mut best = 0.0_f32;
    for factor in [0.993_f32, 1.0, 1.007] {
        let f = freq_hz * factor;
        if f >= sample_rate * 0.48 {
            continue;
        }
        best = best.max(goertzel_single(samples, sample_rate, f));
    }
    best
}

fn goertzel_single(samples: &[f32], sample_rate: f32, freq_hz: f32) -> f32 {
    let n = samples.len() as f32;
    let w = TAU * freq_hz / sample_rate;
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0_f32, 0.0_f32);
    for (i, &x) in samples.iter().enumerate() {
        let win = 0.5 * (1.0 - (TAU * i as f32 / n).cos());
        let s0 = x * win + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
    (power.sqrt() * 2.0) / n
}

/// Compute the 90th-percentile RMS across 100ms frames of `audio` as a loudness reference.
pub fn track_reference_rms(audio: &AudioData) -> f32 {
    if audio.samples.is_empty() || audio.sample_rate == 0 {
        return 0.0;
    }
    let win_len = (audio.sample_rate as usize / 10).max(1);
    let mut rms_vals: Vec<f32> = audio
        .samples
        .chunks(win_len)
        .map(|chunk| {
            let sum_sq: f32 = chunk
                .iter()
                .map(|&x| if x.is_finite() { x * x } else { 0.0 })
                .sum();
            (sum_sq / chunk.len() as f32).sqrt()
        })
        .collect();
    if rms_vals.is_empty() {
        return 0.0;
    }
    rms_vals.sort_by(|a, b| a.total_cmp(b));
    rms_vals[(rms_vals.len() * 9 / 10).min(rms_vals.len() - 1)]
}

/// Attach neural onset peaks from `posteriorgrams` and actual waveform RMS/Goertzel evidence
/// from `audio` to every raw Basic Pitch [`basic_pitch::NoteEvent`].
pub fn enrich_notes(
    raw_notes: &[basic_pitch::NoteEvent],
    posteriorgrams: &Posteriorgrams,
    audio: &AudioData,
) -> Vec<EnrichedNote> {
    let onset_slice = posteriorgrams.onset.as_slice();
    let n_frames = posteriorgrams.n_frames();
    let ref_rms = track_reference_rms(audio).max(1e-5);
    let sr = audio.sample_rate.max(1) as f32;

    raw_notes
        .iter()
        .filter(|n| (PIANO_MIN_MIDI..=PIANO_MAX_MIDI).contains(&n.pitch))
        .map(|n| {
            let start_ms = (n.start_s.max(0.0) * 1000.0).round() as u64;
            let end_ms = (n.end_s.max(0.0) * 1000.0).round() as u64;

            let bin = (n.pitch as usize).saturating_sub(PIANO_MIN_MIDI as usize).min(87);
            let mut onset_peak = 0.0_f32;
            if n_frames > 0 && onset_slice.len() >= n_frames * 88 {
                let f_lo = n.start_frame.saturating_sub(2);
                let f_hi = (n.start_frame + 2).min(n_frames - 1);
                for f in f_lo..=f_hi {
                    onset_peak = onset_peak.max(onset_slice[f * 88 + bin]);
                }
            }

            let s0 = ((n.start_s.max(0.0) * sr as f64) as usize).min(audio.samples.len());
            // Analyze first ~150ms (or full note if shorter) for attack energy & fundamental.
            let end_probe_s = (n.start_s + 0.15).min(n.end_s.max(n.start_s + 0.06));
            let s1 = ((end_probe_s * sr as f64) as usize)
                .min(audio.samples.len())
                .max(s0);
            let seg = &audio.samples[s0..s1];

            let local_rms = if seg.is_empty() {
                0.0
            } else {
                let sum_sq: f32 = seg.iter().map(|&x| x * x).sum();
                (sum_sq / seg.len() as f32).sqrt()
            };

            let f0 = midi_to_hz(n.pitch);
            let mag_f0 = goertzel_peak_mag(seg, sr, f0);
            let mag_2f0 = goertzel_peak_mag(seg, sr, f0 * 2.0);

            EnrichedNote {
                pitch: n.pitch,
                start_time_ms: start_ms,
                end_time_ms: end_ms.max(start_ms),
                velocity: n.amplitude.clamp(0.0, 1.0),
                onset_peak,
                pitch_bends: n.pitch_bends.clone(),
                local_rms,
                local_rms_ratio: local_rms / ref_rms,
                mag_f0,
                mag_2f0,
            }
        })
        .collect()
}

/// Returns `true` if a note's pitch contour looks like a fixed-pitch piano string
/// rather than a vibrato vocal or pitch-bending string instrument.
pub fn is_piano_pitch_stable(pitch_bends: Option<&[i32]>) -> bool {
    let Some(bends) = pitch_bends else {
        return true;
    };
    if bends.len() < 6 {
        return true;
    }
    let body = &bends[1..bends.len() - 1];
    let min_b = *body.iter().min().unwrap_or(&0);
    let max_b = *body.iter().max().unwrap_or(&0);
    let range = max_b - min_b;
    let mean_abs = body.iter().map(|&b| b.abs() as f32).sum::<f32>() / (body.len() as f32);

    range < 6 && mean_abs <= 1.60
}

/// Merge consecutive back-to-back segments of the same pitch caused by sustain-pedal ripples
/// or mid-note dips unless the second segment has a genuinely strong hammer re-strike onset.
pub fn merge_sustain_splits(mut notes: Vec<EnrichedNote>) -> Vec<EnrichedNote> {
    notes.sort_by_key(|n| (n.start_time_ms, n.pitch));

    let mut merged: Vec<EnrichedNote> = Vec::with_capacity(notes.len());
    for note in notes {
        if let Some(prev) = merged
            .iter_mut()
            .rev()
            .take(12)
            .find(|p| p.pitch == note.pitch)
        {
            let gap = note.start_time_ms.saturating_sub(prev.end_time_ms);
            // If touching/near-touching (<= 55ms gap) on the same pitch without a crisp hammer
            // re-strike (onset_peak < 0.78), treat as continuation of the held piano string!
            if gap <= 55 && note.onset_peak < 0.78 {
                prev.end_time_ms = prev.end_time_ms.max(note.end_time_ms);
                prev.velocity = prev.velocity.max(note.velocity);
                continue;
            }
        }
        merged.push(note);
    }

    merged
}

/// Filter out silence ghosts, sub-harmonic octave hallucinations (`m1 << m2`),
/// bowed-string/vocal bleed (weak onset + weak fundamental), and vibrato lines.
pub fn filter_piano_evidence(notes: Vec<EnrichedNote>, track_ref_rms: f32) -> Vec<EnrichedNote> {
    let mut kept = Vec::with_capacity(notes.len());
    let global_scale = track_ref_rms.max(0.05);

    for note in notes {
        // 1. Reject silence / room-noise hallucinations (e.g. pedal hum before song begins).
        if note.local_rms_ratio < 0.055 {
            continue;
        }

        // 2. Reject heavy singing / violin vibrato / slides.
        if !is_piano_pitch_stable(note.pitch_bends.as_deref()) {
            continue;
        }

        // Scale spectral checks relative to the local window RMS so pianissimo passages
        // are preserved while ghost notes masked by louder chords are still rejected.
        let local_scale = note.local_rms.max(global_scale * 0.12);

        // 3. Reject sub-harmonic ghosts: when actual energy at f0 is tiny compared to 2*f0
        //    (e.g., Basic Pitch hallucinating C3 when only C4 is playing).
        let min_f0_to_2f0 = if note.pitch < 48 { 0.14 } else { 0.24 };
        if note.mag_2f0 > 0.06 * local_scale && note.mag_f0 < note.mag_2f0 * min_f0_to_2f0 {
            continue;
        }

        // 4. Require actual fundamental energy relative to local window loudness.
        let f0_floor = if note.pitch < 48 {
            0.035 * local_scale
        } else {
            0.055 * local_scale
        };
        if note.mag_f0 < f0_floor && (note.pitch >= 48 || note.mag_2f0 < 0.12 * local_scale) {
            continue;
        }

        // 5. Piano hammer onset confidence gate:
        //    - Crisp piano strikes have strong neural onset (>= 0.72).
        //    - Soft legato piano notes must have strong sustained confidence (velocity >= 0.56).
        let is_crisp_strike = note.onset_peak >= 0.72 && note.velocity >= 0.34;
        let is_clear_legato =
            note.onset_peak >= 0.46 && note.velocity >= 0.56 && note.mag_f0 >= 0.08 * local_scale;
        let is_file_start_note =
            note.start_time_ms < 200 && note.velocity >= 0.65 && note.mag_f0 >= 0.15 * local_scale;

        if !is_crisp_strike && !is_clear_legato && !is_file_start_note {
            continue;
        }

        kept.push(note);
    }

    kept
}

/// Suppress simultaneous harmonic overtone ghosts (`+12`, `+19`, `+24`) AND sub-harmonic ghosts
/// (`-12`, `-24`) when a much stronger real note is sounding simultaneously.
pub fn suppress_harmonic_ghosts(mut notes: Vec<EnrichedNote>) -> Vec<EnrichedNote> {
    notes.sort_by_key(|n| (n.start_time_ms, n.pitch));

    let mut keep = vec![true; notes.len()];
    for i in 0..notes.len() {
        let cand = &notes[i];
        for (j, other) in notes.iter().enumerate() {
            if i == j || !keep[j] {
                continue;
            }
            let near_onset = cand.start_time_ms.abs_diff(other.start_time_ms) <= 50;
            let inside_sustain = cand.start_time_ms >= other.start_time_ms
                && cand.start_time_ms <= other.end_time_ms;

            if !(near_onset || inside_sustain) {
                continue;
            }

            // Case A: Candidate is an UPPER harmonic ghost (+12, +19, +24) of a stronger fundamental.
            if cand.pitch > other.pitch {
                let diff = cand.pitch - other.pitch;
                let weak_own_overtone = cand.mag_2f0 < cand.mag_f0 * 0.25;
                let vel_limit = match diff {
                    12 if weak_own_overtone => 0.82,
                    12 => 0.68,
                    19 => 0.78,
                    24 => 0.80,
                    _ => continue,
                };
                if cand.velocity < other.velocity * vel_limit
                    && cand.onset_peak <= other.onset_peak + 0.05
                {
                    keep[i] = false;
                    break;
                }
            }

            // Case B: Candidate is a SUB-HARMONIC ghost (-12, -24) below a stronger note,
            // with much weaker real fundamental energy than the upper note.
            if cand.pitch < other.pitch {
                let diff = other.pitch - cand.pitch;
                if matches!(diff, 12 | 24)
                    && cand.mag_f0 < other.mag_f0 * 0.35
                    && cand.onset_peak < other.onset_peak
                {
                    keep[i] = false;
                    break;
                }
            }
        }
    }

    notes
        .into_iter()
        .zip(keep)
        .filter_map(|(n, k)| k.then_some(n))
        .collect()
}

/// Within each `chord_window_ms` onset cluster, keep at most `max_notes` strongest voices.
pub fn cap_chord_polyphony(
    mut notes: Vec<NoteEvent>,
    chord_window_ms: u64,
    max_notes: usize,
) -> Vec<NoteEvent> {
    if notes.is_empty() || max_notes == 0 {
        return notes;
    }
    notes.sort_by_key(|n| (n.start_time_ms, n.pitch));

    let mut out = Vec::with_capacity(notes.len());
    let mut i = 0;

    while i < notes.len() {
        let cluster_start = notes[i].start_time_ms;
        let mut j = i + 1;
        while j < notes.len()
            && notes[j].start_time_ms.saturating_sub(cluster_start) <= chord_window_ms
        {
            j += 1;
        }

        let cluster = &notes[i..j];
        if cluster.len() <= max_notes {
            out.extend_from_slice(cluster);
        } else {
            let mut indices: Vec<usize> = (0..cluster.len()).collect();
            indices.sort_by(|&a, &b| {
                cluster[b]
                    .velocity
                    .total_cmp(&cluster[a].velocity)
                    .then_with(|| cluster[b].pitch.cmp(&cluster[a].pitch))
            });
            indices.truncate(max_notes);
            indices.sort_unstable();
            for idx in indices {
                out.push(cluster[idx].clone());
            }
        }

        i = j;
    }

    out.sort_by_key(|n| (n.start_time_ms, n.pitch));
    out
}

/// Run the complete waveform-verified piano refinement pipeline.
pub fn refine_piano_notes(
    raw_notes: &[basic_pitch::NoteEvent],
    posteriorgrams: &Posteriorgrams,
    audio: &AudioData,
) -> Vec<NoteEvent> {
    let ref_rms = track_reference_rms(audio);
    let enriched = enrich_notes(raw_notes, posteriorgrams, audio);
    let merged = merge_sustain_splits(enriched);
    let verified = filter_piano_evidence(merged, ref_rms);
    let deghosted = suppress_harmonic_ghosts(verified);

    let events: Vec<NoteEvent> = deghosted.iter().map(EnrichedNote::to_note_event).collect();
    cap_chord_polyphony(events, 50, 5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_note(
        pitch: u8,
        start: u64,
        end: u64,
        vel: f32,
        onset: f32,
        m1: f32,
        m2: f32,
    ) -> EnrichedNote {
        EnrichedNote {
            pitch,
            start_time_ms: start,
            end_time_ms: end,
            velocity: vel,
            onset_peak: onset,
            pitch_bends: None,
            local_rms: 0.12,
            local_rms_ratio: 0.8,
            mag_f0: m1,
            mag_2f0: m2,
        }
    }

    #[test]
    fn pitch_stability_keeps_piano_and_rejects_vocal_slides() {
        assert!(is_piano_pitch_stable(Some(&[1, 0, 0, 0, 1, 0, 0, -1])));
        assert!(!is_piano_pitch_stable(Some(&[0, -3, -2, 0, 2, 3, 2, 0])));
        assert!(!is_piano_pitch_stable(Some(&[0, 2, 2, 2, 2, 2, 2, 0])));
    }

    #[test]
    fn merge_sustain_splits_combines_weak_retriggers_but_keeps_real_restrikes() {
        let notes = vec![
            mk_note(55, 2672, 2846, 0.79, 0.96, 0.03, 0.02),
            mk_note(55, 2846, 5703, 0.74, 0.55, 0.03, 0.02), // 0ms gap, weak onset -> merge!
            mk_note(55, 5710, 6200, 0.78, 0.94, 0.03, 0.02), // strong hammer restrike -> keep!
        ];
        let merged = merge_sustain_splits(notes);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].start_time_ms, 2672);
        assert_eq!(merged[0].end_time_ms, 5703);
        assert_eq!(merged[1].start_time_ms, 5710);
    }

    #[test]
    fn filter_piano_evidence_rejects_silence_and_sub_octave_ghosts() {
        let mut silence_ghost = mk_note(31, 1045, 1637, 0.50, 0.80, 0.001, 0.001);
        silence_ghost.local_rms_ratio = 0.01;
        let sub_octave = mk_note(48, 76768, 77302, 0.46, 0.66, 0.0043, 0.0664);
        let real_c4 = mk_note(60, 76756, 77663, 0.66, 0.97, 0.0665, 0.0370);

        let kept = filter_piano_evidence(vec![silence_ghost, sub_octave, real_c4], 0.15);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].pitch, 60);
    }

    #[test]
    fn suppress_harmonic_ghosts_removes_weak_upper_and_sub_octaves() {
        let notes = vec![
            mk_note(67, 74885, 75769, 0.57, 0.95, 0.0745, 0.0350), // Real G4
            mk_note(79, 74885, 75572, 0.42, 0.76, 0.0350, 0.0025), // Weak G5 2nd-harmonic ghost
            mk_note(55, 74885, 75071, 0.38, 0.75, 0.0080, 0.0745), // Sub-octave G3 ghost
            mk_note(64, 74885, 75700, 0.65, 0.92, 0.0600, 0.0250), // Real E4
        ];
        let res = suppress_harmonic_ghosts(notes);
        let pitches: Vec<u8> = res.iter().map(|n| n.pitch).collect();
        assert_eq!(pitches, vec![64, 67]);
    }
}
