//! Shared note-matching primitives and wait-for-user practice comparison engine.

use crate::types::{DetectedNote, NoteEvent, NoteStatus, PracticeNote};

/// Configuration shared by both Practice (wait-for-user) and Game (falling notes) modes.
#[derive(Debug, Clone)]
pub struct ComparatorConfig {
    /// Allowed timing tolerance around a target onset in milliseconds (default ±150ms).
    pub timing_tolerance_ms: u64,
    /// Allowed pitch difference in semitones (default 0 = exact MIDI match; configurable to 1).
    pub pitch_tolerance_semitones: u8,
    /// Notes whose start times fall within this window (ms) are grouped as a chord.
    pub chord_window_ms: u64,
    /// Cooldown (ms) after a Hit during which the same still-ringing pitch is ignored.
    pub post_hit_cooldown_ms: u64,
    /// Minimum interval (ms) between reporting repeated identical wrong-pitch frames.
    pub wrong_debounce_ms: u64,
}

impl Default for ComparatorConfig {
    fn default() -> Self {
        Self {
            timing_tolerance_ms: 150,
            pitch_tolerance_semitones: 0,
            chord_window_ms: 50,
            post_hit_cooldown_ms: 250,
            wrong_debounce_ms: 250,
        }
    }
}

/// Shared pure pitch-matching check used by both Practice and Game modes.
pub fn pitch_matches(detected_pitch: u8, target_pitch: u8, tolerance_semitones: u8) -> bool {
    detected_pitch.abs_diff(target_pitch) <= tolerance_semitones
}

/// Shared pure timing-window check: true when `song_time_ms` is within `±tolerance_ms`
/// of `target_start_ms`.
pub fn is_within_timing_window(song_time_ms: i64, target_start_ms: i64, tolerance_ms: u64) -> bool {
    song_time_ms.abs_diff(target_start_ms) <= tolerance_ms
}

/// True once `song_time_ms` has passed beyond `target_start_ms + tolerance_ms`.
pub fn is_past_miss_window(song_time_ms: i64, target_start_ms: i64, tolerance_ms: u64) -> bool {
    song_time_ms > target_start_ms.saturating_add(tolerance_ms as i64)
}

/// True when `detected_pitch` is still within the post-hit ringing cooldown of `last_hit`.
pub fn is_in_cooldown(
    last_event: Option<(u8, u64)>,
    detected_pitch: u8,
    timestamp_ms: u64,
    cooldown_ms: u64,
) -> bool {
    match last_event {
        Some((prev_pitch, prev_ms)) => {
            detected_pitch == prev_pitch && timestamp_ms.saturating_sub(prev_ms) < cooldown_ms
        }
        None => false,
    }
}

/// One step in the practice/game sequence: either a single note or a simultaneous chord.
#[derive(Debug, Clone)]
pub struct PracticeStep {
    pub notes: Vec<PracticeNote>,
}

impl PracticeStep {
    /// Unique sorted MIDI pitches in this step (all highlighted on the piano keyboard).
    pub fn pitches(&self) -> Vec<u8> {
        let mut p: Vec<u8> = self.notes.iter().map(|n| n.target.pitch).collect();
        p.sort_unstable();
        p.dedup();
        p
    }

    /// Required pitch to satisfy this step in monophonic MVP mode:
    /// the highest note (melody note) of the chord, or the single note itself.
    pub fn required_pitch(&self) -> Option<u8> {
        self.notes.iter().map(|n| n.target.pitch).max()
    }

    /// Earliest onset time among notes in this step.
    pub fn start_time_ms(&self) -> u64 {
        self.notes
            .iter()
            .map(|n| n.target.start_time_ms)
            .min()
            .unwrap_or(0)
    }

    /// Aggregate status of this step (derived from its notes).
    pub fn status(&self) -> NoteStatus {
        if self.notes.iter().all(|n| n.status == NoteStatus::Hit) {
            NoteStatus::Hit
        } else if self.notes.iter().all(|n| n.status == NoteStatus::Missed) {
            NoteStatus::Missed
        } else if self.notes.iter().any(|n| n.status == NoteStatus::WrongPitch) {
            NoteStatus::WrongPitch
        } else {
            NoteStatus::Pending
        }
    }

    /// Set the status of all notes in this step.
    pub fn set_status(&mut self, status: NoteStatus) {
        for pn in &mut self.notes {
            pn.status = status.clone();
        }
    }
}

/// Result of evaluating a detected microphone note against the current target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComparisonOutcome {
    /// User matched the current target note (step marked Hit and advanced).
    Hit {
        detected_pitch: u8,
        target_pitch: u8,
    },
    /// User played an incorrect pitch (step stays active in wait-for-user mode).
    WrongPitch {
        detected_pitch: u8,
        expected_pitch: u8,
    },
    /// Ignored (session completed, post-hit ringing cooldown, or debounced repeat).
    Ignored,
}

/// Stateful comparison engine for wait-for-user piano practice.
#[derive(Debug, Clone)]
pub struct NoteComparator {
    config: ComparatorConfig,
    steps: Vec<PracticeStep>,
    current_step: usize,
    hits: usize,
    last_hit: Option<(u8, u64)>,
    last_wrong: Option<(u8, u64)>,
}

impl NoteComparator {
    /// Create a comparator from a time-sorted list of [`NoteEvent`]s.
    pub fn new(notes: Vec<NoteEvent>, config: ComparatorConfig) -> Self {
        let steps = group_into_steps(notes, config.chord_window_ms);
        Self {
            config,
            steps,
            current_step: 0,
            hits: 0,
            last_hit: None,
            last_wrong: None,
        }
    }

    /// Configuration currently in use.
    #[allow(dead_code)]
    pub fn config(&self) -> &ComparatorConfig {
        &self.config
    }

    /// Total number of practice steps (single notes + grouped chords).
    pub fn total_steps(&self) -> usize {
        self.steps.len()
    }

    /// Total number of individual transcribed notes across all steps.
    #[allow(dead_code)]
    pub fn total_notes(&self) -> usize {
        self.steps.iter().map(|s| s.notes.len()).sum()
    }

    /// Index of the currently active step (`0..=total_steps()`).
    pub fn current_step_index(&self) -> usize {
        self.current_step
    }

    /// Number of steps completed with a Hit.
    pub fn hits(&self) -> usize {
        self.hits
    }

    /// Returns true once all steps have been completed or skipped.
    pub fn is_completed(&self) -> bool {
        self.current_step >= self.steps.len()
    }

    /// Returns the currently active step, if any.
    pub fn current_step(&self) -> Option<&PracticeStep> {
        self.steps.get(self.current_step)
    }

    /// Returns all MIDI pitches to highlight for the active step (empty if finished).
    pub fn current_target_pitches(&self) -> Vec<u8> {
        self.current_step()
            .map(PracticeStep::pitches)
            .unwrap_or_default()
    }

    /// Read-only view of all practice steps and their per-note statuses.
    #[allow(dead_code)]
    pub fn steps(&self) -> &[PracticeStep] {
        &self.steps
    }

    /// Check if `detected_pitch` matches `target_pitch` within configured semitone tolerance.
    pub fn pitch_matches(&self, detected_pitch: u8, target_pitch: u8) -> bool {
        pitch_matches(
            detected_pitch,
            target_pitch,
            self.config.pitch_tolerance_semitones,
        )
    }

    /// Check if `timestamp_ms` falls within `±timing_tolerance_ms` of `target_start_ms`.
    #[allow(dead_code)]
    pub fn is_within_timing_window(&self, timestamp_ms: u64, target_start_ms: u64) -> bool {
        is_within_timing_window(
            timestamp_ms as i64,
            target_start_ms as i64,
            self.config.timing_tolerance_ms,
        )
    }

    /// Evaluate a [`DetectedNote`] in **wait-for-user mode**.
    pub fn process_detected(&mut self, detected: &DetectedNote) -> ComparisonOutcome {
        let Some(expected_pitch) = self.current_step().and_then(PracticeStep::required_pitch) else {
            return ComparisonOutcome::Ignored;
        };

        if is_in_cooldown(
            self.last_hit,
            detected.pitch,
            detected.timestamp_ms,
            self.config.post_hit_cooldown_ms,
        ) {
            return ComparisonOutcome::Ignored;
        }

        if self.pitch_matches(detected.pitch, expected_pitch) {
            if let Some(step) = self.steps.get_mut(self.current_step) {
                step.set_status(NoteStatus::Hit);
            }
            self.hits += 1;
            self.current_step += 1;
            self.last_hit = Some((detected.pitch, detected.timestamp_ms));
            self.last_wrong = None;
            return ComparisonOutcome::Hit {
                detected_pitch: detected.pitch,
                target_pitch: expected_pitch,
            };
        }

        if is_in_cooldown(
            self.last_wrong,
            detected.pitch,
            detected.timestamp_ms,
            self.config.wrong_debounce_ms,
        ) {
            return ComparisonOutcome::Ignored;
        }

        if let Some(step) = self.steps.get_mut(self.current_step) {
            for pn in &mut step.notes {
                if pn.status == NoteStatus::Pending {
                    pn.status = NoteStatus::WrongPitch;
                }
            }
        }
        self.last_wrong = Some((detected.pitch, detected.timestamp_ms));

        ComparisonOutcome::WrongPitch {
            detected_pitch: detected.pitch,
            expected_pitch,
        }
    }

    /// Evaluate a [`DetectedNote`] with explicit onset timing tolerance (`±timing_tolerance_ms`).
    #[allow(dead_code)]
    pub fn process_detected_timed(&mut self, detected: &DetectedNote) -> ComparisonOutcome {
        let Some(step) = self.current_step() else {
            return ComparisonOutcome::Ignored;
        };
        if !self.is_within_timing_window(detected.timestamp_ms, step.start_time_ms()) {
            return ComparisonOutcome::Ignored;
        }
        self.process_detected(detected)
    }

    /// Skip the currently active step, marking its notes as [`NoteStatus::Missed`].
    pub fn skip(&mut self) -> bool {
        let Some(step) = self.steps.get_mut(self.current_step) else {
            return false;
        };
        step.set_status(NoteStatus::Missed);
        self.current_step += 1;
        self.last_wrong = None;
        true
    }

    /// Reset all practice progress and score back to the first note.
    pub fn reset(&mut self) {
        for step in &mut self.steps {
            step.set_status(NoteStatus::Pending);
        }
        self.current_step = 0;
        self.hits = 0;
        self.last_hit = None;
        self.last_wrong = None;
    }

    /// Timestamp (ms) of the currently active step (or song end if completed).
    pub fn current_time_ms(&self) -> u64 {
        if let Some(step) = self.current_step() {
            step.start_time_ms()
        } else {
            self.song_duration_ms()
        }
    }

    /// Total song length (ms) covered by all steps.
    pub fn song_duration_ms(&self) -> u64 {
        self.steps
            .iter()
            .flat_map(|s| s.notes.iter())
            .map(|pn| pn.target.end_time_ms.max(pn.target.start_time_ms + 120))
            .max()
            .unwrap_or(0)
    }

    /// Jump Practice Mode to the first step at or after `target_ms`, restoring later steps to Pending.
    pub fn seek_to_ms(&mut self, target_ms: u64) {
        if self.steps.is_empty() {
            return;
        }
        let idx = self
            .steps
            .iter()
            .position(|s| s.start_time_ms() >= target_ms)
            .unwrap_or(self.steps.len().saturating_sub(1));

        let mut hits = 0usize;
        for (i, step) in self.steps.iter_mut().enumerate() {
            if i < idx {
                if step.status() == NoteStatus::Hit {
                    hits += 1;
                } else {
                    step.set_status(NoteStatus::Missed);
                }
            } else {
                step.set_status(NoteStatus::Pending);
            }
        }
        self.current_step = idx;
        self.hits = hits;
        self.last_hit = None;
        self.last_wrong = None;
    }
}

/// Group time-sorted notes into single-note or chord steps using `chord_window_ms`.
pub fn group_into_steps(mut notes: Vec<NoteEvent>, chord_window_ms: u64) -> Vec<PracticeStep> {
    notes.sort_by_key(|n| (n.start_time_ms, n.pitch));

    let mut steps: Vec<PracticeStep> = Vec::new();
    for note in notes {
        let practice_note = PracticeNote {
            target: note,
            status: NoteStatus::Pending,
        };

        let append_to_last = steps
            .last()
            .map(|last| {
                practice_note
                    .target
                    .start_time_ms
                    .saturating_sub(last.start_time_ms())
                    <= chord_window_ms
            })
            .unwrap_or(false);

        if append_to_last {
            steps.last_mut().unwrap().notes.push(practice_note);
        } else {
            steps.push(PracticeStep {
                notes: vec![practice_note],
            });
        }
    }

    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(pitch: u8, start_ms: u64) -> NoteEvent {
        NoteEvent {
            pitch,
            start_time_ms: start_ms,
            end_time_ms: start_ms + 300,
            velocity: 0.8,
        }
    }

    fn detected(pitch: u8, timestamp_ms: u64) -> DetectedNote {
        DetectedNote {
            pitch,
            timestamp_ms,
            confidence: 0.9,
        }
    }

    #[test]
    fn single_note_progression_hit_wrong_skip_and_reset() {
        let notes = vec![note(60, 0), note(62, 500), note(64, 1000)];
        let mut cmp = NoteComparator::new(notes, ComparatorConfig::default());

        assert_eq!(cmp.total_steps(), 3);
        assert_eq!(cmp.current_target_pitches(), vec![60]);
        assert_eq!(cmp.hits(), 0);

        let res = cmp.process_detected(&detected(61, 100));
        assert_eq!(
            res,
            ComparisonOutcome::WrongPitch {
                detected_pitch: 61,
                expected_pitch: 60
            }
        );
        assert_eq!(cmp.current_step_index(), 0);
        assert_eq!(cmp.steps()[0].notes[0].status, NoteStatus::WrongPitch);

        let res = cmp.process_detected(&detected(60, 200));
        assert_eq!(
            res,
            ComparisonOutcome::Hit {
                detected_pitch: 60,
                target_pitch: 60
            }
        );
        assert_eq!(cmp.hits(), 1);
        assert_eq!(cmp.current_step_index(), 1);
        assert_eq!(cmp.steps()[0].notes[0].status, NoteStatus::Hit);

        let res = cmp.process_detected(&detected(60, 250));
        assert_eq!(res, ComparisonOutcome::Ignored);

        assert!(cmp.skip());
        assert_eq!(cmp.steps()[1].notes[0].status, NoteStatus::Missed);
        assert_eq!(cmp.current_step_index(), 2);

        let res = cmp.process_detected(&detected(64, 1000));
        assert!(matches!(res, ComparisonOutcome::Hit { .. }));
        assert!(cmp.is_completed());
        assert_eq!(cmp.hits(), 2);

        assert_eq!(
            cmp.process_detected(&detected(64, 2000)),
            ComparisonOutcome::Ignored
        );

        cmp.reset();
        assert!(!cmp.is_completed());
        assert_eq!(cmp.current_step_index(), 0);
        assert_eq!(cmp.hits(), 0);
        assert!(cmp
            .steps()
            .iter()
            .all(|s| s.notes.iter().all(|n| n.status == NoteStatus::Pending)));
    }

    #[test]
    fn chord_groups_simultaneous_notes_and_requires_highest_note() {
        let notes = vec![
            note(60, 100),
            note(64, 115),
            note(67, 130),
            note(69, 600),
        ];
        let mut cmp = NoteComparator::new(notes, ComparatorConfig::default());

        assert_eq!(cmp.total_steps(), 2);
        assert_eq!(cmp.total_notes(), 4);
        assert_eq!(cmp.current_target_pitches(), vec![60, 64, 67]);

        let res = cmp.process_detected(&detected(60, 120));
        assert_eq!(
            res,
            ComparisonOutcome::WrongPitch {
                detected_pitch: 60,
                expected_pitch: 67
            }
        );

        let res = cmp.process_detected(&detected(67, 250));
        assert_eq!(
            res,
            ComparisonOutcome::Hit {
                detected_pitch: 67,
                target_pitch: 67
            }
        );
        assert_eq!(cmp.hits(), 1);
        assert_eq!(cmp.current_target_pitches(), vec![69]);
    }

    #[test]
    fn configurable_semitone_tolerance_and_timing_window() {
        let cfg = ComparatorConfig {
            timing_tolerance_ms: 150,
            pitch_tolerance_semitones: 1,
            ..Default::default()
        };
        let mut cmp = NoteComparator::new(vec![note(60, 500)], cfg);

        assert!(!cmp.is_within_timing_window(300, 500));
        assert!(cmp.is_within_timing_window(350, 500));
        assert!(cmp.is_within_timing_window(650, 500));
        assert!(!cmp.is_within_timing_window(651, 500));

        assert_eq!(
            cmp.process_detected_timed(&detected(61, 200)),
            ComparisonOutcome::Ignored
        );

        let res = cmp.process_detected_timed(&detected(61, 600));
        assert_eq!(
            res,
            ComparisonOutcome::Hit {
                detected_pitch: 61,
                target_pitch: 60
            }
        );
    }

    #[test]
    fn repeated_same_target_note_requires_cooldown_between_hits() {
        let notes = vec![note(60, 0), note(60, 500)];
        let mut cmp = NoteComparator::new(notes, ComparatorConfig::default());

        assert!(matches!(
            cmp.process_detected(&detected(60, 100)),
            ComparisonOutcome::Hit { .. }
        ));
        assert_eq!(
            cmp.process_detected(&detected(60, 150)),
            ComparisonOutcome::Ignored
        );
        assert_eq!(cmp.current_step_index(), 1);

        assert!(matches!(
            cmp.process_detected(&detected(60, 400)),
            ComparisonOutcome::Hit { .. }
        ));
        assert!(cmp.is_completed());
        assert_eq!(cmp.hits(), 2);
    }

    #[test]
    fn comparator_seek_to_ms_jumps_forward_and_rewinds_steps() {
        let notes = vec![note(60, 1000), note(64, 2000), note(67, 3000)];
        let mut cmp = NoteComparator::new(notes, ComparatorConfig::default());

        cmp.seek_to_ms(2000);
        assert_eq!(cmp.current_step_index(), 1);
        assert_eq!(cmp.current_time_ms(), 2000);
        assert_eq!(cmp.current_target_pitches(), vec![64]);

        // Rewind to beginning -> step 0 becomes active & Pending again.
        cmp.seek_to_ms(0);
        assert_eq!(cmp.current_step_index(), 0);
        assert_eq!(cmp.current_time_ms(), 1000);
        assert_eq!(cmp.steps()[0].status(), NoteStatus::Pending);
    }
}
