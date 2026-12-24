//! Pure falling-notes game state machine reusing shared comparison primitives.
//!
//! No `egui` dependency so all timing, hit, wrong, and miss decisions are unit-testable.

use crate::engine::comparator::{
    group_into_steps, is_in_cooldown, is_past_miss_window, is_within_timing_window, pitch_matches,
    ComparatorConfig, PracticeStep,
};
use crate::types::{DetectedNote, NoteEvent, NoteStatus};

/// Default lead-in before `song_time_ms = 0` so the opening notes scroll smoothly into view.
pub const DEFAULT_LEAD_IN_MS: i64 = 2000;
/// Grace period (ms) after the final note resolves so hit/miss animations finish before results.
pub const END_ANIMATION_GRACE_MS: i64 = 550;

/// One falling step (single note or simultaneous chord) tracked by [`GameEngine`].
#[derive(Debug, Clone)]
pub struct GameStep {
    pub practice: PracticeStep,
    /// Song timestamp (ms) when this step transitioned to `Hit` or `Missed`.
    pub resolved_at_song_ms: Option<i64>,
    /// Song timestamp (ms) when a wrong pitch shook this active step.
    pub wrong_shake_at_song_ms: Option<i64>,
}

impl GameStep {
    pub fn status(&self) -> NoteStatus {
        self.practice.status()
    }

    pub fn is_resolved(&self) -> bool {
        matches!(self.status(), NoteStatus::Hit | NoteStatus::Missed)
    }

    pub fn start_time_ms(&self) -> i64 {
        self.practice.start_time_ms() as i64
    }
}

/// Side-effects emitted on each clock tick of the game loop.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GameTickEvents {
    /// Pitches of notes that timed out and were newly marked `Missed` on this tick.
    pub newly_missed_pitches: Vec<u8>,
    /// True when all notes have been resolved (microphone can stop).
    pub all_resolved: bool,
    /// True once end-of-song animations have finished and the results screen should display.
    pub show_results: bool,
}

/// Outcome of evaluating a detected microphone note during Game Mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameHitOutcome {
    Hit {
        step_index: usize,
        detected_pitch: u8,
        target_pitch: u8,
    },
    Wrong {
        step_index: Option<usize>,
        detected_pitch: u8,
        expected_pitch: Option<u8>,
    },
    Ignored,
}

/// Stateful falling-notes game engine.
#[derive(Debug, Clone)]
pub struct GameEngine {
    config: ComparatorConfig,
    lead_in_ms: i64,
    steps: Vec<GameStep>,
    song_time_ms: i64,
    hits: usize,
    misses: usize,
    all_resolved_at_song_ms: Option<i64>,
    last_hit: Option<(u8, u64)>,
    last_wrong: Option<(u8, u64)>,
}

impl GameEngine {
    pub fn new(notes: Vec<NoteEvent>, config: ComparatorConfig) -> Self {
        let grouped = group_into_steps(notes, config.chord_window_ms);
        let steps = grouped
            .into_iter()
            .map(|practice| GameStep {
                practice,
                resolved_at_song_ms: None,
                wrong_shake_at_song_ms: None,
            })
            .collect();

        Self {
            config,
            lead_in_ms: DEFAULT_LEAD_IN_MS,
            steps,
            song_time_ms: -DEFAULT_LEAD_IN_MS,
            hits: 0,
            misses: 0,
            all_resolved_at_song_ms: None,
            last_hit: None,
            last_wrong: None,
        }
    }

    pub fn lead_in_ms(&self) -> i64 {
        self.lead_in_ms
    }

    pub fn song_time_ms(&self) -> i64 {
        self.song_time_ms
    }

    pub fn total_steps(&self) -> usize {
        self.steps.len()
    }

    pub fn hits(&self) -> usize {
        self.hits
    }

    pub fn misses(&self) -> usize {
        self.misses
    }

    pub fn resolved_steps(&self) -> usize {
        self.hits + self.misses
    }

    pub fn steps(&self) -> &[GameStep] {
        &self.steps
    }

    pub fn accuracy_percent(&self) -> f32 {
        let total = self.steps.len();
        if total == 0 {
            0.0
        } else {
            (self.hits as f32 / total as f32) * 100.0
        }
    }

    pub fn is_all_resolved(&self) -> bool {
        !self.steps.is_empty() && self.resolved_steps() >= self.steps.len()
    }

    pub fn should_show_results(&self) -> bool {
        match self.all_resolved_at_song_ms {
            Some(done_ms) => self.song_time_ms >= done_ms + END_ANIMATION_GRACE_MS,
            None => false,
        }
    }

    /// Index of the earliest unresolved step (closest to the hit line).
    pub fn active_step_index(&self) -> Option<usize> {
        self.steps.iter().position(|s| !s.is_resolved())
    }

    /// Pitches of the earliest unresolved step (for keyboard target highlight & bottom bar).
    pub fn active_target_pitches(&self) -> Vec<u8> {
        self.active_step_index()
            .map(|idx| self.steps[idx].practice.pitches())
            .unwrap_or_default()
    }

    /// Advance the game clock to `song_time_ms`, expiring any notes past their miss window.
    pub fn tick(&mut self, song_time_ms: i64) -> GameTickEvents {
        self.song_time_ms = song_time_ms;
        let mut newly_missed = Vec::new();

        for step in &mut self.steps {
            if step.is_resolved() {
                continue;
            }
            if is_past_miss_window(
                song_time_ms,
                step.start_time_ms(),
                self.config.timing_tolerance_ms,
            ) {
                step.practice.set_status(NoteStatus::Missed);
                step.resolved_at_song_ms = Some(song_time_ms);
                self.misses += 1;
                newly_missed.extend(step.practice.pitches());
            }
        }

        if self.is_all_resolved() && self.all_resolved_at_song_ms.is_none() {
            self.all_resolved_at_song_ms = Some(song_time_ms);
        }

        GameTickEvents {
            newly_missed_pitches: newly_missed,
            all_resolved: self.is_all_resolved(),
            show_results: self.should_show_results(),
        }
    }

    /// Evaluate a detected microphone note at the current `song_time_ms`.
    ///
    /// Rules (documented in `DECISIONS.md`):
    /// - Looks for an unresolved step inside `±timing_tolerance_ms` whose required pitch matches.
    ///   If found -> marks `Hit`, increments score, returns `GameHitOutcome::Hit`.
    /// - Otherwise, if an unresolved step is inside the hit window -> marks it `WrongPitch` and
    ///   shakes it red, keeping it active so the player can recover before timeout.
    /// - If no step is inside the hit window -> returns `GameHitOutcome::Wrong` with
    ///   `step_index: None` so the played key shakes red without falsely marking future blocks.
    pub fn process_detected(&mut self, detected: &DetectedNote) -> GameHitOutcome {
        if self.is_all_resolved() {
            return GameHitOutcome::Ignored;
        }

        if is_in_cooldown(
            self.last_hit,
            detected.pitch,
            detected.timestamp_ms,
            self.config.post_hit_cooldown_ms,
        ) {
            return GameHitOutcome::Ignored;
        }

        let song_ms = self.song_time_ms;
        let tol_ms = self.config.timing_tolerance_ms;
        let semi_tol = self.config.pitch_tolerance_semitones;

        // 1. Check if any unresolved step currently inside ±timing_tolerance_ms matches the pitch.
        let matching_idx = self.steps.iter().enumerate().find_map(|(idx, step)| {
            if step.is_resolved() {
                return None;
            }
            if !is_within_timing_window(song_ms, step.start_time_ms(), tol_ms) {
                return None;
            }
            let target_pitch = step.practice.required_pitch()?;
            if pitch_matches(detected.pitch, target_pitch, semi_tol) {
                Some((idx, target_pitch))
            } else {
                None
            }
        });

        if let Some((idx, target_pitch)) = matching_idx {
            let step = &mut self.steps[idx];
            step.practice.set_status(NoteStatus::Hit);
            step.resolved_at_song_ms = Some(song_ms);
            step.wrong_shake_at_song_ms = None;
            self.hits += 1;
            self.last_hit = Some((detected.pitch, detected.timestamp_ms));
            self.last_wrong = None;
            if self.is_all_resolved() && self.all_resolved_at_song_ms.is_none() {
                self.all_resolved_at_song_ms = Some(song_ms);
            }
            return GameHitOutcome::Hit {
                step_index: idx,
                detected_pitch: detected.pitch,
                target_pitch,
            };
        }

        // Debounce sustained wrong notes.
        if is_in_cooldown(
            self.last_wrong,
            detected.pitch,
            detected.timestamp_ms,
            self.config.wrong_debounce_ms,
        ) {
            return GameHitOutcome::Ignored;
        }
        self.last_wrong = Some((detected.pitch, detected.timestamp_ms));

        // 2. Check if there is an active unresolved step currently inside the hit window.
        let active_in_window = self.steps.iter().enumerate().find_map(|(idx, step)| {
            if step.is_resolved() {
                return None;
            }
            if is_within_timing_window(song_ms, step.start_time_ms(), tol_ms) {
                Some(idx)
            } else {
                None
            }
        });

        if let Some(idx) = active_in_window {
            let step = &mut self.steps[idx];
            for pn in &mut step.practice.notes {
                if pn.status == NoteStatus::Pending {
                    pn.status = NoteStatus::WrongPitch;
                }
            }
            step.wrong_shake_at_song_ms = Some(song_ms);
            let expected = step.practice.required_pitch();
            GameHitOutcome::Wrong {
                step_index: Some(idx),
                detected_pitch: detected.pitch,
                expected_pitch: expected,
            }
        } else {
            let expected = self
                .active_step_index()
                .and_then(|i| self.steps[i].practice.required_pitch());
            GameHitOutcome::Wrong {
                step_index: None,
                detected_pitch: detected.pitch,
                expected_pitch: expected,
            }
        }
    }

    /// Reset game state to the start of the song (ready for Play Again).
    pub fn reset(&mut self) {
        for step in &mut self.steps {
            step.practice.set_status(NoteStatus::Pending);
            step.resolved_at_song_ms = None;
            step.wrong_shake_at_song_ms = None;
        }
        self.song_time_ms = -self.lead_in_ms;
        self.hits = 0;
        self.misses = 0;
        self.all_resolved_at_song_ms = None;
        self.last_hit = None;
        self.last_wrong = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(pitch: u8, start_ms: u64, end_ms: u64) -> NoteEvent {
        NoteEvent {
            pitch,
            start_time_ms: start_ms,
            end_time_ms: end_ms,
            velocity: 0.8,
        }
    }

    fn detected(pitch: u8, ts_ms: u64) -> DetectedNote {
        DetectedNote {
            pitch,
            timestamp_ms: ts_ms,
            confidence: 0.9,
        }
    }

    #[test]
    fn hit_within_tolerance_window_scores_and_advances() {
        let mut game = GameEngine::new(
            vec![note(60, 1000, 1400), note(64, 2000, 2400)],
            ComparatorConfig::default(),
        );

        // Before tolerance window (1000 - 150 = 850): playing C4 does not hit step 0 yet.
        game.tick(700);
        let early = game.process_detected(&detected(60, 100));
        assert!(matches!(early, GameHitOutcome::Wrong { step_index: None, .. }));
        assert_eq!(game.hits(), 0);

        // Inside tolerance window (920 is within 1000 ± 150): C4 hits step 0.
        game.tick(920);
        let hit = game.process_detected(&detected(60, 500));
        assert_eq!(
            hit,
            GameHitOutcome::Hit {
                step_index: 0,
                detected_pitch: 60,
                target_pitch: 60
            }
        );
        assert_eq!(game.hits(), 1);
        assert_eq!(game.active_step_index(), Some(1));
        assert_eq!(game.steps()[0].status(), NoteStatus::Hit);
    }

    #[test]
    fn wrong_pitch_in_window_marks_wrong_and_allows_recovery_before_timeout() {
        let mut game = GameEngine::new(
            vec![note(60, 1000, 1400)],
            ComparatorConfig::default(),
        );

        game.tick(980);
        let wrong = game.process_detected(&detected(62, 100));
        assert_eq!(
            wrong,
            GameHitOutcome::Wrong {
                step_index: Some(0),
                detected_pitch: 62,
                expected_pitch: Some(60)
            }
        );
        assert_eq!(game.steps()[0].status(), NoteStatus::WrongPitch);
        assert_eq!(game.steps()[0].wrong_shake_at_song_ms, Some(980));
        assert!(!game.steps()[0].is_resolved());

        // Player recovers with C4 before 1150ms -> turns into Hit!
        game.tick(1060);
        let hit = game.process_detected(&detected(60, 200));
        assert!(matches!(hit, GameHitOutcome::Hit { step_index: 0, .. }));
        assert_eq!(game.hits(), 1);
        assert_eq!(game.misses(), 0);
        assert!(game.is_all_resolved());
    }

    #[test]
    fn unplayed_note_misses_past_tolerance_and_triggers_results() {
        let mut game = GameEngine::new(
            vec![note(60, 1000, 1300), note(64, 2000, 2300)],
            ComparatorConfig::default(),
        );

        // At 1150ms (exact upper boundary), still pending.
        let ev1 = game.tick(1150);
        assert!(ev1.newly_missed_pitches.is_empty());
        assert_eq!(game.misses(), 0);

        // At 1151ms, note 0 misses.
        let ev2 = game.tick(1151);
        assert_eq!(ev2.newly_missed_pitches, vec![60]);
        assert_eq!(game.misses(), 1);
        assert_eq!(game.steps()[0].status(), NoteStatus::Missed);
        assert!(!ev2.all_resolved);

        // Hit second note at 2000ms.
        game.tick(2000);
        assert!(matches!(
            game.process_detected(&detected(64, 500)),
            GameHitOutcome::Hit { step_index: 1, .. }
        ));
        assert!(game.is_all_resolved());
        assert!((game.accuracy_percent() - 50.0).abs() < 1e-3);

        // Results show after grace period.
        assert!(!game.should_show_results());
        let ev_done = game.tick(2000 + END_ANIMATION_GRACE_MS);
        assert!(ev_done.show_results);

        // Reset restores everything cleanly.
        game.reset();
        assert_eq!(game.hits(), 0);
        assert_eq!(game.misses(), 0);
        assert!(!game.is_all_resolved());
        assert!(!game.should_show_results());
        assert_eq!(game.song_time_ms(), -DEFAULT_LEAD_IN_MS);
    }

    #[test]
    fn semitone_tolerance_is_shared_with_game_mode() {
        let cfg = ComparatorConfig {
            pitch_tolerance_semitones: 1,
            ..Default::default()
        };
        let mut game = GameEngine::new(vec![note(60, 1000, 1400)], cfg);
        game.tick(1000);
        let res = game.process_detected(&detected(61, 100));
        assert!(matches!(res, GameHitOutcome::Hit { target_pitch: 60, .. }));
    }
}
