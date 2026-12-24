//! Real-time monophonic pitch detection using McLeod Pitch Method (`pitch-detection`).

use pitch_detection::detector::mcleod::McLeodDetector;
use pitch_detection::detector::PitchDetector;

use crate::types::{hz_to_midi, DetectedNote, PIANO_MAX_MIDI, PIANO_MIN_MIDI};

/// Configuration for real-time monophonic pitch detection.
#[derive(Debug, Clone)]
pub struct PitchDetectorConfig {
    /// Input audio sample rate in Hz (e.g. 44,100 or 48,000).
    pub sample_rate: u32,
    /// Analysis window size in samples (4096 @ 48 kHz ≈ 85 ms, covers down to A0 = 27.5 Hz).
    pub window_size: usize,
    /// Hop size between consecutive detections in samples (1024 @ 48 kHz ≈ 21 ms).
    pub hop_size: usize,
    /// Minimum clarity/confidence in `0.0..=1.0` to accept a pitch (default 0.7).
    pub confidence_threshold: f32,
    /// Minimum RMS signal level to reject room noise/silence.
    pub rms_threshold: f32,
}

impl Default for PitchDetectorConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            window_size: 4096,
            hop_size: 1024,
            confidence_threshold: 0.7,
            rms_threshold: 0.015,
        }
    }
}

/// Streaming real-time monophonic pitch detector.
pub struct RealtimePitchDetector {
    config: PitchDetectorConfig,
    detector: McLeodDetector<f32>,
    buffer: Vec<f32>,
}

impl RealtimePitchDetector {
    pub fn new(config: PitchDetectorConfig) -> Self {
        let padding = config.window_size / 2;
        let detector = McLeodDetector::new(config.window_size, padding);
        let buffer = Vec::with_capacity(config.window_size * 2);
        Self {
            config,
            detector,
            buffer,
        }
    }

    #[allow(dead_code)]
    pub fn config(&self) -> &PitchDetectorConfig {
        &self.config
    }

    /// Analyze a single full window (`window.len() == config.window_size`) and return
    /// a [`DetectedNote`] if a confident piano-range pitch is present.
    pub fn detect_window(&mut self, window: &[f32], timestamp_ms: u64) -> Option<DetectedNote> {
        if window.len() != self.config.window_size || self.config.sample_rate == 0 {
            return None;
        }

        let power_threshold =
            self.config.rms_threshold * self.config.rms_threshold * (self.config.window_size as f32);

        let pitch = self.detector.get_pitch(
            window,
            self.config.sample_rate as usize,
            power_threshold,
            self.config.confidence_threshold,
        )?;

        if !pitch.clarity.is_finite() || pitch.clarity < self.config.confidence_threshold {
            return None;
        }

        let midi = hz_to_midi(pitch.frequency)?;
        if !(PIANO_MIN_MIDI..=PIANO_MAX_MIDI).contains(&midi) {
            return None;
        }

        Some(DetectedNote {
            pitch: midi,
            timestamp_ms,
            confidence: pitch.clarity.clamp(0.0, 1.0),
        })
    }

    /// Feed a chunk of mono `f32` audio samples and collect any detected notes.
    pub fn push_samples(&mut self, samples: &[f32], timestamp_ms: u64) -> Vec<DetectedNote> {
        self.buffer.extend_from_slice(samples);
        let mut detected = Vec::new();
        let win = self.config.window_size;
        let hop = self.config.hop_size.max(1);

        while self.buffer.len() >= win {
            let slice: Vec<f32> = self.buffer[..win].to_vec();
            if let Some(note) = self.detect_window(&slice, timestamp_ms) {
                detected.push(note);
            }
            let drain_n = hop.min(self.buffer.len());
            self.buffer.drain(..drain_n);
        }

        detected
    }

    /// Clear buffered audio samples.
    #[allow(dead_code)]
    pub fn reset(&mut self) {
        self.buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn sine_wave(freq_hz: f32, sample_rate: u32, len: usize, amp: f32) -> Vec<f32> {
        (0..len)
            .map(|i| amp * (TAU * freq_hz * i as f32 / sample_rate as f32).sin())
            .collect()
    }

    #[test]
    fn detects_standard_piano_notes() {
        let cfg = PitchDetectorConfig::default();
        let mut det = RealtimePitchDetector::new(cfg.clone());

        let cases = [
            (82.41_f32, 40_u8),   // E2
            (261.63_f32, 60_u8),  // C4
            (440.0_f32, 69_u8),   // A4
            (1046.50_f32, 84_u8), // C6
        ];

        for (freq, expected_midi) in cases {
            let win = sine_wave(freq, cfg.sample_rate, cfg.window_size, 0.4);
            let note = det
                .detect_window(&win, 100)
                .unwrap_or_else(|| panic!("expected pitch for {freq} Hz"));
            assert_eq!(note.pitch, expected_midi, "freq={freq} Hz");
            assert!(note.confidence >= cfg.confidence_threshold);
            assert_eq!(note.timestamp_ms, 100);
        }
    }

    #[test]
    fn rejects_silence_and_quiet_signals() {
        let cfg = PitchDetectorConfig::default();
        let mut det = RealtimePitchDetector::new(cfg.clone());

        let silence = vec![0.0_f32; cfg.window_size];
        assert!(det.detect_window(&silence, 0).is_none());

        let too_quiet = sine_wave(440.0, cfg.sample_rate, cfg.window_size, 0.002);
        assert!(det.detect_window(&too_quiet, 0).is_none());
    }

    #[test]
    fn rejects_broadband_noise_below_confidence_threshold() {
        let cfg = PitchDetectorConfig::default();
        let mut det = RealtimePitchDetector::new(cfg.clone());

        // Deterministic LCG white noise.
        let mut state: u32 = 0x1234_5678;
        let noise: Vec<f32> = (0..cfg.window_size)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let u = (state as f32) / (u32::MAX as f32);
                (u * 2.0 - 1.0) * 0.3
            })
            .collect();

        assert!(det.detect_window(&noise, 50).is_none());
    }

    #[test]
    fn rejects_frequencies_outside_piano_range() {
        let cfg = PitchDetectorConfig::default();
        let mut det = RealtimePitchDetector::new(cfg.clone());

        let too_high = sine_wave(6000.0, cfg.sample_rate, cfg.window_size, 0.4);
        assert!(det.detect_window(&too_high, 0).is_none());
    }

    #[test]
    fn streaming_push_samples_accumulates_chunks() {
        let cfg = PitchDetectorConfig::default();
        let mut det = RealtimePitchDetector::new(cfg.clone());

        let full = sine_wave(440.0, cfg.sample_rate, cfg.window_size + cfg.hop_size, 0.4);
        let mut all_detected = Vec::new();
        for chunk in full.chunks(256) {
            all_detected.extend(det.push_samples(chunk, 250));
        }

        assert!(!all_detected.is_empty());
        assert!(all_detected.iter().all(|n| n.pitch == 69));
    }
}
