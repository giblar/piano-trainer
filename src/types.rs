use serde::{Deserialize, Serialize};

/// Lowest MIDI note on an 88-key piano (A0).
pub const PIANO_MIN_MIDI: u8 = 21;
/// Highest MIDI note on an 88-key piano (C8).
pub const PIANO_MAX_MIDI: u8 = 108;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteEvent {
    pub pitch: u8, // MIDI note number (21-108)
    pub start_time_ms: u64,
    pub end_time_ms: u64,
    pub velocity: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DetectedNote {
    pub pitch: u8,
    pub timestamp_ms: u64,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteStatus {
    Pending,
    Hit,
    Missed,
    WrongPitch,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PracticeNote {
    pub target: NoteEvent,
    pub status: NoteStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppState {
    Idle,
    LoadingAudio,
    Transcribing,
    ReadyToPractice,
    Practicing,
    Error(String),
}

/// Active interaction mode selected in the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppMode {
    #[default]
    Practice,
    Game,
}

/// Decoded mono PCM audio data.
#[derive(Debug, Clone)]
pub struct AudioData {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub duration_secs: f32,
}

/// Convert a MIDI note number (0-127) to its scientific pitch name (e.g., 60 -> "C4", 21 -> "A0").
pub fn midi_to_note_name(midi: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let note = NAMES[(midi % 12) as usize];
    let octave = (midi as i32 / 12) - 1;
    format!("{note}{octave}")
}

/// Returns true if the given MIDI note is a black key on a piano.
pub fn is_black_key(midi: u8) -> bool {
    matches!(midi % 12, 1 | 3 | 6 | 8 | 10)
}

/// Convert frequency in Hz to the nearest MIDI note number (clamped to 0..=127).
pub fn hz_to_midi(hz: f32) -> Option<u8> {
    if !hz.is_finite() || hz <= 0.0 {
        return None;
    }
    let midi = 69.0 + 12.0 * (hz / 440.0).log2();
    let rounded = midi.round();
    if (0.0..=127.0).contains(&rounded) {
        Some(rounded as u8)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_names_match_standard_piano() {
        assert_eq!(midi_to_note_name(21), "A0");
        assert_eq!(midi_to_note_name(60), "C4");
        assert_eq!(midi_to_note_name(69), "A4");
        assert_eq!(midi_to_note_name(108), "C8");
        assert_eq!(midi_to_note_name(61), "C#4");
    }

    #[test]
    fn black_key_detection() {
        assert!(!is_black_key(60)); // C4
        assert!(is_black_key(61)); // C#4
        assert!(!is_black_key(64)); // E4
        assert!(!is_black_key(65)); // F4
        assert!(is_black_key(66)); // F#4
    }

    #[test]
    fn hz_to_midi_converts_reference_pitches() {
        assert_eq!(hz_to_midi(440.0), Some(69));
        assert_eq!(hz_to_midi(261.6256), Some(60));
        assert_eq!(hz_to_midi(27.5), Some(21));
        assert_eq!(hz_to_midi(4186.01), Some(108));
        assert_eq!(hz_to_midi(0.0), None);
        assert_eq!(hz_to_midi(-100.0), None);
        assert_eq!(hz_to_midi(f32::NAN), None);
    }
}
