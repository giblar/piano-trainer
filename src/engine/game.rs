//! Pure falling-notes game state machine reusing shared comparison primitives.
//!
//! Supports:
//! - **Wait-for-note mode (default)**: blocks scroll smoothly toward the hit line and pause
//!   right on the line until the user plays the matching pitch via microphone (or presses Skip),
//!   preventing notes from scrolling past and being missed involuntarily.
//! - **Demo / Auto-Play sync**: follows the synthesizer's audio clock, auto-triggering hit
//!   animations and active key highlights as the computer plays the transcribed song.

use crate::audio::synth::initial_song_time_ms;
use crate::engine::comparator::{
    group_into_steps, is_in_cooldown, is_past_miss_window, is_within_timing_window, pitch_matches,
    ComparatorConfig, PracticeStep,
};
use crate::types::{DetectedNote, NoteEvent, NoteStatus};

/// Default lead-in before the first note arrives at the hit line (ms).
pub const DEFAULT_LEAD_IN_MS: i64 = 1800;
/// Grace period (ms) after the final note resolves so hit/miss animations finish before results.
pub const END_ANIMATION_GRACE_MS: i64 = 550;

/// One falling step (single note or simultaneous chord) tracked by [`GameEngine`].
#[derive(Debug, Clone)]
pub struct GameStep {
    pub practice: PracticeStep,
    /// Monotonic visual clock timestamp (ms) when this step transitioned to `Hit` or `Missed`.
    pub resolved_at_visual_ms: Option<i64>,
    /// Monotonic visual clock timestamp (ms) when a wrong pitch shook this active step.
    pub wrong_shake_at_visual_ms: Option<i64>,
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
    wait_for_input: bool,
    initial_song_ms: i64,
    steps: Vec<GameStep>,
    song_time_ms: i64,
    /// Monotonic visual clock (ms) that keeps running even while `song_time_ms` is paused
    /// waiting for microphone input, so wrong shakes and hit sparkles always animate smoothly.
    visual_time_ms: i64,
    waiting_for_hit: bool,
    hits: usize,
    misses: usize,
    all_resolved_at_visual_ms: Option<i64>,
    last_hit: Option<(u8, u64)>,
    last_wrong: Option<(u8, u64)>,
}

impl GameEngine {
    pub fn new(notes: Vec<NoteEvent>, config: ComparatorConfig) -> Self {
        let initial_song_ms = initial_song_time_ms(&notes, DEFAULT_LEAD_IN_MS);
        let grouped = group_into_steps(notes, config.chord_window_ms);
        let steps = grouped
            .into_iter()
            .map(|practice| GameStep {
                practice,
                resolved_at_visual_ms: None,
                wrong_shake_at_visual_ms: None,
            })
            .collect();

        Self {
            config,
            wait_for_input: true,
            initial_song_ms,
            steps,
            song_time_ms: initial_song_ms,
            visual_time_ms: 0,
            waiting_for_hit: false,
            hits: 0,
            misses: 0,
            all_resolved_at_visual_ms: None,
            last_hit: None,
            last_wrong: None,
        }
    }

    #[cfg(test)]
    pub fn with_wait_for_input(mut self, wait: bool) -> Self {
        self.wait_for_input = wait;
        self
    }

    pub fn song_time_ms(&self) -> i64 {
        self.song_time_ms
    }

    pub fn visual_time_ms(&self) -> i64 {
        self.visual_time_ms
    }

    pub fn is_waiting_for_hit(&self) -> bool {
        self.waiting_for_hit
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

    /// Total song length (ms) covered by all steps.
    pub fn song_duration_ms(&self) -> u64 {
        self.steps
            .iter()
            .flat_map(|s| s.practice.notes.iter())
            .map(|pn| pn.target.end_time_ms.max(pn.target.start_time_ms + 120))
            .max()
            .unwrap_or(0)
    }

    /// Scrub/seek the falling highway to `target_ms` (forward or backward).
    ///
    /// Notes at or after `target_ms` are restored to `Pending` so rewinding lets the player
    /// replay any section cleanly; earlier notes are marked resolved cleanly.
    pub fn seek_to_ms(&mut self, target_ms: i64, is_demo: bool) {
        let max_ms = self.song_duration_ms() as i64;
        let clamped = target_ms.clamp(0, max_ms);
        self.song_time_ms = clamped;
        self.waiting_for_hit = false;
        self.all_resolved_at_visual_ms = None;
        self.last_hit = None;
        self.last_wrong = None;

        let mut hits = 0usize;
        let mut misses = 0usize;

        for step in &mut self.steps {
            if step.start_time_ms() < clamped {
                if is_demo {
                    step.practice.set_status(NoteStatus::Hit);
                    step.resolved_at_visual_ms = Some(self.visual_time_ms.saturating_sub(1000));
                    step.wrong_shake_at_visual_ms = None;
                    hits += 1;
                } else {
                    match step.status() {
                        NoteStatus::Hit => {
                            hits += 1;
                        }
                        _ => {
                            step.practice.set_status(NoteStatus::Missed);
                            step.resolved_at_visual_ms =
                                Some(self.visual_time_ms.saturating_sub(1000));
                            step.wrong_shake_at_visual_ms = None;
                            misses += 1;
                        }
                    }
                }
            } else {
                step.practice.set_status(NoteStatus::Pending);
                step.resolved_at_visual_ms = None;
                step.wrong_shake_at_visual_ms = None;
            }
        }

        self.hits = hits;
        self.misses = misses;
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
        match self.all_resolved_at_visual_ms {
            Some(done_ms) => self.visual_time_ms >= done_ms + END_ANIMATION_GRACE_MS,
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

    /// Pitches of notes currently sounding at `self.song_time_ms` (for Demo playback highlights).
    pub fn sounding_pitches(&self) -> Vec<u8> {
        let t = self.song_time_ms;
        let mut pitches = Vec::new();
        for gstep in &self.steps {
            for pn in &gstep.practice.notes {
                let start = pn.target.start_time_ms as i64;
                let end = pn.target.end_time_ms.max(pn.target.start_time_ms + 120) as i64;
                if t >= start && t <= end {
                    pitches.push(pn.target.pitch);
                }
            }
        }
        pitches.sort_unstable();
        pitches.dedup();
        pitches
    }

    /// Advance the game by `dt_ms` milliseconds.
    ///
    /// In Wait-for-Note mode (`wait_for_input == true`), `song_time_ms` pauses right on the
    /// active step's `start_time_ms` until the player plays the matching pitch (or skips).
    pub fn advance(&mut self, dt_ms: i64) -> GameTickEvents {
        let dt = dt_ms.max(0);
        self.visual_time_ms += dt;

        if self.is_all_resolved() {
            self.song_time_ms += dt;
            self.waiting_for_hit = false;
            if self.all_resolved_at_visual_ms.is_none() {
                self.all_resolved_at_visual_ms = Some(self.visual_time_ms);
            }
            return GameTickEvents {
                newly_missed_pitches: Vec::new(),
                all_resolved: true,
                show_results: self.should_show_results(),
            };
        }

        if self.wait_for_input {
            if let Some(idx) = self.active_step_index() {
                let target_ms = self.steps[idx].start_time_ms();
                let next_ms = self.song_time_ms + dt;
                if next_ms >= target_ms {
                    self.song_time_ms = target_ms;
                    self.waiting_for_hit = true;
                } else {
                    self.song_time_ms = next_ms;
                    self.waiting_for_hit = false;
                }
            }
            return GameTickEvents {
                newly_missed_pitches: Vec::new(),
                all_resolved: false,
                show_results: false,
            };
        }

        // Non-wait timed mode: scroll continuously and miss notes past +tolerance_ms.
        let next_ms = self.song_time_ms + dt;
        self.song_time_ms = next_ms;
        self.waiting_for_hit = false;
        let mut newly_missed = Vec::new();

        for step in &mut self.steps {
            if step.is_resolved() {
                continue;
            }
            if is_past_miss_window(
                next_ms,
                step.start_time_ms(),
                self.config.timing_tolerance_ms,
            ) {
                step.practice.set_status(NoteStatus::Missed);
                step.resolved_at_visual_ms = Some(self.visual_time_ms);
                self.misses += 1;
                newly_missed.extend(step.practice.pitches());
            }
        }

        if self.is_all_resolved() && self.all_resolved_at_visual_ms.is_none() {
            self.all_resolved_at_visual_ms = Some(self.visual_time_ms);
        }

        GameTickEvents {
            newly_missed_pitches: newly_missed,
            all_resolved: self.is_all_resolved(),
            show_results: self.should_show_results(),
        }
    }

    /// Synchronize the falling highway to an external Demo / Auto-Play synthesizer clock.
    ///
    /// Automatically resolves steps as they cross the hit line and returns newly triggered
    /// pitches so the piano keyboard can animate them in sync with the audio.
    pub fn sync_demo(&mut self, demo_song_time_ms: i64, dt_ms: i64) -> Vec<u8> {
        self.visual_time_ms += dt_ms.max(0);
        self.song_time_ms = demo_song_time_ms;
        self.waiting_for_hit = false;

        let mut triggered_pitches = Vec::new();
        for step in &mut self.steps {
            if step.is_resolved() {
                continue;
            }
            if demo_song_time_ms >= step.start_time_ms() {
                step.practice.set_status(NoteStatus::Hit);
                step.resolved_at_visual_ms = Some(self.visual_time_ms);
                self.hits += 1;
                triggered_pitches.extend(step.practice.pitches());
            }
        }
        triggered_pitches
    }

    /// Evaluate a detected microphone note at the current `song_time_ms`.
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

        // 1. Check if any unresolved step inside ±timing_tolerance_ms (or waiting at hit line) matches.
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
            step.resolved_at_visual_ms = Some(self.visual_time_ms);
            step.wrong_shake_at_visual_ms = None;
            self.hits += 1;
            self.waiting_for_hit = false;
            self.last_hit = Some((detected.pitch, detected.timestamp_ms));
            self.last_wrong = None;
            if self.is_all_resolved() && self.all_resolved_at_visual_ms.is_none() {
                self.all_resolved_at_visual_ms = Some(self.visual_time_ms);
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

        // 2. Shake the active in-window / waiting block red without advancing.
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
            step.wrong_shake_at_visual_ms = Some(self.visual_time_ms);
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

    /// Skip the earliest unresolved step (marking it `Missed`) and resume scrolling.
    pub fn skip(&mut self) -> Vec<u8> {
        let Some(idx) = self.active_step_index() else {
            return Vec::new();
        };
        let pitches = self.steps[idx].practice.pitches();
        self.steps[idx].practice.set_status(NoteStatus::Missed);
        self.steps[idx].resolved_at_visual_ms = Some(self.visual_time_ms);
        self.misses += 1;
        self.waiting_for_hit = false;
        self.last_wrong = None;
        if self.is_all_resolved() && self.all_resolved_at_visual_ms.is_none() {
            self.all_resolved_at_visual_ms = Some(self.visual_time_ms);
        }
        pitches
    }

    /// Reset game state to the start of the song (ready for Play Again or Demo).
    pub fn reset(&mut self) {
        for step in &mut self.steps {
            step.practice.set_status(NoteStatus::Pending);
            step.resolved_at_visual_ms = None;
            step.wrong_shake_at_visual_ms = None;
        }
        self.song_time_ms = self.initial_song_ms;
        self.visual_time_ms = 0;
        self.waiting_for_hit = false;
        self.hits = 0;
        self.misses = 0;
        self.all_resolved_at_visual_ms = None;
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
    fn wait_mode_pauses_at_hit_line_and_never_auto_misses() {
        let mut game = GameEngine::new(
            vec![note(60, 1000, 1400), note(64, 2000, 2400)],
            ComparatorConfig::default(),
        );
        // Starts at 1000 - 1800 = -800ms.
        assert_eq!(game.song_time_ms(), -800);

        // Advance 3000ms (way past 1000ms): highway must pause right at 1000ms!
        let ev = game.advance(3000);
        assert_eq!(game.song_time_ms(), 1000);
        assert!(game.is_waiting_for_hit());
        assert!(ev.newly_missed_pitches.is_empty());
        assert_eq!(game.misses(), 0);
        assert_eq!(game.steps()[0].status(), NoteStatus::Pending);

        // Wrong note shakes block using visual_time_ms without unpausing or advancing.
        let wrong = game.process_detected(&detected(62, 100));
        assert_eq!(
            wrong,
            GameHitOutcome::Wrong {
                step_index: Some(0),
                detected_pitch: 62,
                expected_pitch: Some(60)
            }
        );
        assert!(game.is_waiting_for_hit());
        assert_eq!(game.steps()[0].wrong_shake_at_visual_ms, Some(3000));

        // Visual clock continues advancing for shake animation while song_time_ms stays frozen.
        game.advance(100);
        assert_eq!(game.visual_time_ms(), 3100);
        assert_eq!(game.song_time_ms(), 1000);

        // Correct pitch hits step 0 and unpauses scrolling!
        let hit = game.process_detected(&detected(60, 300));
        assert_eq!(
            hit,
            GameHitOutcome::Hit {
                step_index: 0,
                detected_pitch: 60,
                target_pitch: 60
            }
        );
        assert!(!game.is_waiting_for_hit());
        assert_eq!(game.hits(), 1);
        assert_eq!(game.active_step_index(), Some(1));

        // Scrolling now resumes cleanly from 1000ms toward 2000ms.
        game.advance(400);
        assert_eq!(game.song_time_ms(), 1400);
        assert!(!game.is_waiting_for_hit());
    }

    #[test]
    fn early_hit_within_tolerance_flows_without_pausing() {
        let mut game = GameEngine::new(
            vec![note(60, 1000, 1400), note(64, 2000, 2400)],
            ComparatorConfig::default(),
        );
        // Scroll to 920ms (80ms early, within ±150ms tolerance).
        game.advance(1720);
        assert_eq!(game.song_time_ms(), 920);
        assert!(!game.is_waiting_for_hit());

        let hit = game.process_detected(&detected(60, 500));
        assert!(matches!(hit, GameHitOutcome::Hit { step_index: 0, .. }));
        assert_eq!(game.hits(), 1);
        assert_eq!(game.active_step_index(), Some(1));
    }

    #[test]
    fn skip_in_wait_mode_marks_missed_and_resumes_scrolling() {
        let mut game = GameEngine::new(
            vec![note(60, 1000, 1400), note(64, 2000, 2400)],
            ComparatorConfig::default(),
        );
        game.advance(2500);
        assert!(game.is_waiting_for_hit());

        let skipped = game.skip();
        assert_eq!(skipped, vec![60]);
        assert_eq!(game.misses(), 1);
        assert!(!game.is_waiting_for_hit());
        assert_eq!(game.steps()[0].status(), NoteStatus::Missed);

        game.advance(200);
        assert_eq!(game.song_time_ms(), 1200);
    }

    #[test]
    fn demo_sync_auto_hits_notes_and_reports_sounding_pitches() {
        let mut game = GameEngine::new(
            vec![note(60, 1000, 1500), note(64, 1200, 1700)],
            ComparatorConfig::default(),
        );
        assert!(game.sync_demo(900, 16).is_empty());
        assert!(game.sounding_pitches().is_empty());

        let trig1 = game.sync_demo(1050, 150);
        assert_eq!(trig1, vec![60]);
        assert_eq!(game.sounding_pitches(), vec![60]);

        let trig2 = game.sync_demo(1250, 200);
        assert_eq!(trig2, vec![64]);
        assert_eq!(game.sounding_pitches(), vec![60, 64]);
    }

    #[test]
    fn timed_mode_still_expires_unplayed_notes_past_tolerance() {
        let mut game = GameEngine::new(
            vec![note(60, 1000, 1300), note(64, 2000, 2300)],
            ComparatorConfig::default(),
        )
        .with_wait_for_input(false);

        // From -800 -> 1150 (+1950ms): exact upper boundary, still pending.
        let ev1 = game.advance(1950);
        assert!(ev1.newly_missed_pitches.is_empty());

        // +1ms -> 1151ms: note 0 misses.
        let ev2 = game.advance(1);
        assert_eq!(ev2.newly_missed_pitches, vec![60]);
        assert_eq!(game.misses(), 1);

        // Advance to 2000ms and hit note 1.
        game.advance(849);
        assert!(matches!(
            game.process_detected(&detected(64, 500)),
            GameHitOutcome::Hit { step_index: 1, .. }
        ));
        assert!(game.is_all_resolved());
        assert!((game.accuracy_percent() - 50.0).abs() < 1e-3);

        let ev_done = game.advance(END_ANIMATION_GRACE_MS);
        assert!(ev_done.show_results);
    }

    #[test]
    fn semitone_tolerance_is_shared_with_game_mode() {
        let cfg = ComparatorConfig {
            pitch_tolerance_semitones: 1,
            ..Default::default()
        };
        let mut game = GameEngine::new(vec![note(60, 1000, 1400)], cfg);
        game.advance(2000); // paused at 1000ms
        let res = game.process_detected(&detected(61, 100));
        assert!(matches!(res, GameHitOutcome::Hit { target_pitch: 60, .. }));
    }

    #[test]
    fn seek_to_ms_scrubs_forward_and_rewinds_notes_back_to_pending() {
        let mut game = GameEngine::new(
            vec![
                note(60, 1000, 1400),
                note(64, 2000, 2400),
                note(67, 3000, 3400),
            ],
            ComparatorConfig::default(),
        );
        game.seek_to_ms(2200, false);
        assert_eq!(game.song_time_ms(), 2200);
        assert_eq!(game.active_step_index(), Some(2));
        assert_eq!(game.misses(), 2);

        // Rewind to 1500ms -> step 1 & step 2 become fresh Pending again!
        game.seek_to_ms(1500, false);
        assert_eq!(game.song_time_ms(), 1500);
        assert_eq!(game.active_step_index(), Some(1));
        assert_eq!(game.misses(), 1);
        assert_eq!(game.steps()[1].status(), NoteStatus::Pending);
        assert_eq!(game.steps()[2].status(), NoteStatus::Pending);
    }
}
