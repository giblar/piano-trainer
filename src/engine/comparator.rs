//! Note comparison engine and wait-for-user practice progression.

use crate::types::{DetectedNote, NoteEvent, NoteStatus, PracticeNote};

/// Configuration for the note comparison engine.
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

/// One step in the practice sequence: either a single note or a simultaneous chord.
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
        detected_pitch.abs_diff(target_pitch) <= self.config.pitch_tolerance_semitones
    }

    /// Check if `timestamp_ms` falls within `±timing_tolerance_ms` of `target_start_ms`.
    #[allow(dead_code)]
    pub fn is_within_timing_window(&self, timestamp_ms: u64, target_start_ms: u64) -> bool {
        timestamp_ms.abs_diff(target_start_ms) <= self.config.timing_tolerance_ms
    }

    /// Evaluate a [`DetectedNote`] in **wait-for-user mode**.
    ///
    /// - If the pitch matches the current step's required pitch (within semitone tolerance),
    ///   marks the step as [`NoteStatus::Hit`], increments score, and advances.
    /// - Otherwise marks the active step's pending notes as [`NoteStatus::WrongPitch`]
    ///   (keeping it active so the user can retry) and returns [`ComparisonOutcome::WrongPitch`].
    pub fn process_detected(&mut self, detected: &DetectedNote) -> ComparisonOutcome {
        let Some(expected_pitch) = self.current_step().and_then(PracticeStep::required_pitch) else {
            return ComparisonOutcome::Ignored;
        };

        // Ignore the still-ringing tail of the just-hit piano note so it neither
        // falsely triggers a wrong pitch on the next step nor double-hits repeated notes.
        if let Some((hit_pitch, hit_ms)) = self.last_hit {
            if detected.pitch == hit_pitch
                && detected.timestamp_ms.saturating_sub(hit_ms) < self.config.post_hit_cooldown_ms
            {
                return ComparisonOutcome::Ignored;
            }
        }

        if self.pitch_matches(detected.pitch, expected_pitch) {
            if let Some(step) = self.steps.get_mut(self.current_step) {
                for pn in &mut step.notes {
                    pn.status = NoteStatus::Hit;
                }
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

        // Debounce repeated identical wrong-pitch frames from a sustained wrong key.
        if let Some((wrong_pitch, wrong_ms)) = self.last_wrong {
            if detected.pitch == wrong_pitch
                && detected.timestamp_ms.saturating_sub(wrong_ms) < self.config.wrong_debounce_ms
            {
                return ComparisonOutcome::Ignored;
            }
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
        for pn in &mut step.notes {
            pn.status = NoteStatus::Missed;
        }
        self.current_step += 1;
        self.last_wrong = None;
        true
    }

    /// Reset all practice progress and score back to the first note.
    pub fn reset(&mut self) {
        for step in &mut self.steps {
            for pn in &mut step.notes {
                pn.status = NoteStatus::Pending;
            }
        }
        self.current_step = 0;
        self.hits = 0;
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

        // Wrong pitch keeps step active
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

        // Correct pitch marks Hit and advances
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

        // Still-ringing C4 within cooldown is ignored rather than flashing wrong
        let res = cmp.process_detected(&detected(60, 250));
        assert_eq!(res, ComparisonOutcome::Ignored);

        // Skip second note -> Missed
        assert!(cmp.skip());
        assert_eq!(cmp.steps()[1].notes[0].status, NoteStatus::Missed);
        assert_eq!(cmp.current_step_index(), 2);

        // Hit third note -> Completed
        let res = cmp.process_detected(&detected(64, 1000));
        assert!(matches!(res, ComparisonOutcome::Hit { .. }));
        assert!(cmp.is_completed());
        assert_eq!(cmp.hits(), 2);

        // Further detections after completion are ignored
        assert_eq!(
            cmp.process_detected(&detected(64, 2000)),
            ComparisonOutcome::Ignored
        );

        // Reset restores initial state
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
        // C major chord within 50ms + next melody note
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

        // Playing root (60) does not satisfy highest-note rule (67)
        let res = cmp.process_detected(&detected(60, 120));
        assert_eq!(
            res,
            ComparisonOutcome::WrongPitch {
                detected_pitch: 60,
                expected_pitch: 67
            }
        );

        // Playing highest note (67) hits the entire chord step and advances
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

        // Outside ±150ms timing window -> ignored in timed mode
        assert!(!cmp.is_within_timing_window(300, 500));
        assert!(cmp.is_within_timing_window(350, 500));
        assert!(cmp.is_within_timing_window(650, 500));
        assert!(!cmp.is_within_timing_window(651, 500));

        assert_eq!(
            cmp.process_detected_timed(&detected(61, 200)),
            ComparisonOutcome::Ignored
        );

        // Within ±150ms and within ±1 semitone -> Hit!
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
        // Still ringing 50ms later -> ignored
        assert_eq!(
            cmp.process_detected(&detected(60, 150)),
            ComparisonOutcome::Ignored
        );
        assert_eq!(cmp.current_step_index(), 1);

        // Played again after cooldown -> hits second C4
        assert!(matches!(
            cmp.process_detected(&detected(60, 400)),
            ComparisonOutcome::Hit { .. }
        ));
        assert!(cmp.is_completed());
        assert_eq!(cmp.hits(), 2);
    }
}
