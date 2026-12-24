//! Time-based, framerate-independent animation helpers shared by piano keys,
//! status feedback, and falling note blocks.

use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;

use egui::Color32;

use crate::ui::theme;

/// Duration of target highlight color fade-in/out (~150ms).
pub const TARGET_TRANSITION_S: f64 = 0.15;
/// Duration of correct / wrong key flash (~320ms).
pub const FLASH_DURATION_S: f64 = 0.32;
/// Duration of missed key orange/red flash (~450ms).
pub const MISSED_FLASH_DURATION_S: f64 = 0.45;
/// Duration of horizontal shake animation (~200ms).
pub const SHAKE_DURATION_S: f64 = 0.20;
/// Peak amplitude of horizontal shake in pixels.
pub const SHAKE_AMPLITUDE_PX: f32 = 4.5;
/// Number of oscillation cycles during shake.
pub const SHAKE_CYCLES: f32 = 3.0;
/// Duration of floating hit popup ("✓ +1").
pub const POPUP_DURATION_S: f64 = 0.55;
/// Duration of brief score pop animation.
pub const SCORE_POP_DURATION_S: f64 = 0.22;
/// How long a detected mic note keeps a key visually pressed (~180ms).
pub const PRESSED_HOLD_S: f64 = 0.18;

/// Cubic ease-out in `[0, 1]`.
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Linearly interpolate two sRGB colors with `t` clamped to `0.0..=1.0`.
pub fn lerp_color(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let r = (from.r() as f32 * inv + to.r() as f32 * t).round() as u8;
    let g = (from.g() as f32 * inv + to.g() as f32 * t).round() as u8;
    let b = (from.b() as f32 * inv + to.b() as f32 * t).round() as u8;
    let a = (from.a() as f32 * inv + to.a() as f32 * t).round() as u8;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Damped sinusoidal horizontal shake offset in pixels.
///
/// Returns `0.0` before start or once `elapsed_s >= duration_s`.
pub fn shake_offset_x(elapsed_s: f64, duration_s: f64, amplitude_px: f32, cycles: f32) -> f32 {
    if elapsed_s < 0.0 || elapsed_s >= duration_s || duration_s <= 0.0 {
        return 0.0;
    }
    let progress = (elapsed_s / duration_s) as f32;
    let damping = 1.0 - progress;
    (progress * cycles * TAU).sin() * amplitude_px * damping
}

/// Smooth decaying flash intensity in `0.0..=1.0`.
pub fn flash_intensity(elapsed_s: f64, duration_s: f64) -> f32 {
    if elapsed_s < 0.0 || elapsed_s >= duration_s || duration_s <= 0.0 {
        return 0.0;
    }
    let progress = (elapsed_s / duration_s) as f32;
    1.0 - ease_out_cubic(progress)
}

/// Brief scale boost (`1.0 + max_boost` easing back to `1.0`).
pub fn pop_scale(elapsed_s: f64, duration_s: f64, max_boost: f32) -> f32 {
    if elapsed_s < 0.0 || elapsed_s >= duration_s || duration_s <= 0.0 {
        return 1.0;
    }
    let progress = (elapsed_s / duration_s) as f32;
    // Quick rise in first 25%, smooth settle in remaining 75%.
    let envelope = if progress < 0.25 {
        progress / 0.25
    } else {
        1.0 - ease_out_cubic((progress - 0.25) / 0.75)
    };
    1.0 + max_boost * envelope
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashKind {
    Correct,
    Wrong,
    Missed,
}

impl FlashKind {
    pub fn duration_s(self) -> f64 {
        match self {
            FlashKind::Correct | FlashKind::Wrong => FLASH_DURATION_S,
            FlashKind::Missed => MISSED_FLASH_DURATION_S,
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            FlashKind::Correct => theme::SUCCESS,
            FlashKind::Wrong => theme::ERROR,
            FlashKind::Missed => theme::MISSED,
        }
    }
}

/// Per-MIDI-key animation timestamps (in seconds from `egui::InputState::time`).
#[derive(Debug, Default, Clone)]
pub struct KeyAnimState {
    pub is_target: bool,
    pub target_changed_at: Option<f64>,
    pub flash_kind: Option<FlashKind>,
    pub flash_start: Option<f64>,
    pub shake_start: Option<f64>,
    pub pressed_until: Option<f64>,
}

impl KeyAnimState {
    /// Smoothly animated target highlight weight in `0.0..=1.0` (~150ms fade-in/out).
    pub fn target_weight(&self, now_s: f64) -> f32 {
        let Some(changed_at) = self.target_changed_at else {
            return if self.is_target { 1.0 } else { 0.0 };
        };
        let elapsed = (now_s - changed_at).max(0.0);
        let t = ease_out_cubic((elapsed / TARGET_TRANSITION_S) as f32);
        if self.is_target {
            t
        } else {
            1.0 - t
        }
    }

    /// Active flash kind and intensity in `0.0..=1.0`.
    pub fn active_flash(&self, now_s: f64) -> Option<(FlashKind, f32)> {
        let kind = self.flash_kind?;
        let start = self.flash_start?;
        let intensity = flash_intensity(now_s - start, kind.duration_s());
        if intensity > 0.001 {
            Some((kind, intensity))
        } else {
            None
        }
    }

    /// Horizontal shake offset in pixels for wrong hits.
    pub fn shake_x(&self, now_s: f64) -> f32 {
        match self.shake_start {
            Some(start) => shake_offset_x(
                now_s - start,
                SHAKE_DURATION_S,
                SHAKE_AMPLITUDE_PX,
                SHAKE_CYCLES,
            ),
            None => 0.0,
        }
    }

    /// True while the key is visually depressed from recent microphone input.
    pub fn is_pressed(&self, now_s: f64) -> bool {
        self.pressed_until.map(|u| now_s < u).unwrap_or(false)
    }

    pub fn is_animating(&self, now_s: f64) -> bool {
        if let Some(changed) = self.target_changed_at {
            if now_s - changed < TARGET_TRANSITION_S {
                return true;
            }
        }
        if self.active_flash(now_s).is_some() {
            return true;
        }
        if let Some(start) = self.shake_start {
            if now_s - start < SHAKE_DURATION_S {
                return true;
            }
        }
        if self.is_pressed(now_s) {
            return true;
        }
        false
    }
}

/// Floating feedback badge above a struck piano key (e.g., `"✓ +1"`).
#[derive(Debug, Clone)]
pub struct HitPopup {
    pub pitch: u8,
    pub text: String,
    pub color: Color32,
    pub start_time: f64,
}

/// Complete animation state for the piano keyboard and score pop.
#[derive(Debug, Default, Clone)]
pub struct PianoAnimState {
    pub target_pitches: Vec<u8>,
    pub keys: HashMap<u8, KeyAnimState>,
    pub popups: Vec<HitPopup>,
    pub score_pop_start: Option<f64>,
}

impl PianoAnimState {
    pub fn clear(&mut self) {
        self.target_pitches.clear();
        self.keys.clear();
        self.popups.clear();
        self.score_pop_start = None;
    }

    /// Update active target pitches while initiating smooth 150ms transitions.
    pub fn sync_targets(&mut self, new_targets: Vec<u8>, now_s: f64) {
        let new_set: HashSet<u8> = new_targets.iter().copied().collect();

        // Fade out keys that are no longer targets.
        for (&pitch, state) in &mut self.keys {
            if state.is_target && !new_set.contains(&pitch) {
                state.is_target = false;
                state.target_changed_at = Some(now_s);
            }
        }

        // Fade in newly targeted keys.
        for &pitch in &new_targets {
            let state = self.keys.entry(pitch).or_default();
            if !state.is_target {
                state.is_target = true;
                state.target_changed_at = Some(now_s);
            }
        }

        self.target_pitches = new_targets;
    }

    pub fn trigger_pressed(&mut self, pitch: u8, now_s: f64) {
        let state = self.keys.entry(pitch).or_default();
        state.pressed_until = Some(now_s + PRESSED_HOLD_S);
    }

    /// Subtle green key flash + pressed state for Demo Auto-Play (no score pop or +1 badge).
    pub fn trigger_demo_note(&mut self, pitch: u8, now_s: f64) {
        let state = self.keys.entry(pitch).or_default();
        state.flash_kind = Some(FlashKind::Correct);
        state.flash_start = Some(now_s);
        state.shake_start = None;
        state.pressed_until = Some(now_s + PRESSED_HOLD_S);
    }

    pub fn trigger_hit(&mut self, pitch: u8, now_s: f64) {
        let state = self.keys.entry(pitch).or_default();
        state.flash_kind = Some(FlashKind::Correct);
        state.flash_start = Some(now_s);
        state.shake_start = None;
        state.pressed_until = Some(now_s + PRESSED_HOLD_S);
        self.score_pop_start = Some(now_s);
        self.popups.push(HitPopup {
            pitch,
            text: "✓ +1".to_string(),
            color: theme::SUCCESS,
            start_time: now_s,
        });
    }

    pub fn trigger_wrong(&mut self, pitch: u8, now_s: f64) {
        let state = self.keys.entry(pitch).or_default();
        state.flash_kind = Some(FlashKind::Wrong);
        state.flash_start = Some(now_s);
        state.shake_start = Some(now_s);
        state.pressed_until = Some(now_s + PRESSED_HOLD_S);
    }

    pub fn trigger_missed(&mut self, pitches: &[u8], now_s: f64) {
        for &pitch in pitches {
            let state = self.keys.entry(pitch).or_default();
            state.flash_kind = Some(FlashKind::Missed);
            state.flash_start = Some(now_s);
            state.shake_start = None;
        }
    }

    pub fn score_scale(&self, now_s: f64) -> f32 {
        match self.score_pop_start {
            Some(start) => pop_scale(now_s - start, SCORE_POP_DURATION_S, 0.28),
            None => 1.0,
        }
    }

    pub fn prune(&mut self, now_s: f64) {
        self.popups
            .retain(|p| now_s - p.start_time < POPUP_DURATION_S);
        self.keys
            .retain(|_, st| st.is_target || st.is_animating(now_s));
    }

    pub fn has_active_animations(&self, now_s: f64) -> bool {
        if !self.popups.is_empty() {
            return true;
        }
        if let Some(start) = self.score_pop_start {
            if now_s - start < SCORE_POP_DURATION_S {
                return true;
            }
        }
        self.keys.values().any(|st| st.is_animating(now_s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shake_offset_oscillates_and_stops_cleanly() {
        assert_eq!(shake_offset_x(-0.01, 0.2, 5.0, 3.0), 0.0);
        assert_eq!(shake_offset_x(0.25, 0.2, 5.0, 3.0), 0.0);
        let mid = shake_offset_x(0.02, 0.2, 5.0, 3.0);
        assert!(mid.abs() > 0.1 && mid.abs() <= 5.0);
        let late = shake_offset_x(0.18, 0.2, 5.0, 3.0);
        assert!(late.abs() < 1.5);
    }

    #[test]
    fn flash_and_target_transitions_are_time_based() {
        let mut anim = PianoAnimState::default();
        anim.sync_targets(vec![60], 1.0);

        let w0 = anim.keys[&60].target_weight(1.0);
        let w_mid = anim.keys[&60].target_weight(1.075);
        let w_end = anim.keys[&60].target_weight(1.2);
        assert!(w0 < 0.05);
        assert!(w_mid > 0.5 && w_mid < 0.99);
        assert!((w_end - 1.0).abs() < 1e-4);

        anim.trigger_hit(60, 2.0);
        assert!(anim.keys[&60].active_flash(2.05).is_some());
        assert!(anim.keys[&60].active_flash(2.5).is_none());
        assert!(anim.score_scale(2.05) > 1.05);
        assert!((anim.score_scale(2.5) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn lerp_color_interpolates_endpoints_and_midpoint() {
        let a = Color32::from_rgb(0, 100, 200);
        let b = Color32::from_rgb(100, 200, 0);
        assert_eq!(lerp_color(a, b, 0.0), a);
        assert_eq!(lerp_color(a, b, 1.0), b);
        assert_eq!(lerp_color(a, b, 0.5), Color32::from_rgb(50, 150, 100));
    }
}
