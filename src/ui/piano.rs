//! Virtual 88-key piano keyboard (A0–C8, MIDI 21–108) rendered with `egui`.

use std::time::{Duration, Instant};

use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Sense, Stroke, Ui, Vec2};

use crate::types::{is_black_key, midi_to_note_name, PIANO_MAX_MIDI, PIANO_MIN_MIDI};

/// Duration of correct (green) and wrong (red) key flash feedback.
pub const FLASH_DURATION: Duration = Duration::from_millis(300);

/// Number of white keys on an 88-key piano (A0..=C8).
pub const WHITE_KEY_COUNT: usize = 52;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashKind {
    Correct,
    Wrong,
}

#[derive(Debug, Clone, Copy)]
pub struct KeyFlash {
    pub pitch: u8,
    pub kind: FlashKind,
    pub expires_at: Instant,
}

/// Visual highlight state for the 88-key keyboard.
#[derive(Debug, Default, Clone)]
pub struct PianoHighlights {
    pub target_pitches: Vec<u8>,
    pub flashes: Vec<KeyFlash>,
}

impl PianoHighlights {
    pub fn set_targets(&mut self, pitches: Vec<u8>) {
        self.target_pitches = pitches;
    }

    pub fn clear(&mut self) {
        self.target_pitches.clear();
        self.flashes.clear();
    }

    pub fn trigger_flash(&mut self, pitch: u8, kind: FlashKind, now: Instant) {
        self.flashes.retain(|f| f.pitch != pitch);
        self.flashes.push(KeyFlash {
            pitch,
            kind,
            expires_at: now + FLASH_DURATION,
        });
    }

    pub fn prune_expired(&mut self, now: Instant) {
        self.flashes.retain(|f| f.expires_at > now);
    }

    pub fn has_active_flashes(&self, now: Instant) -> bool {
        self.flashes.iter().any(|f| f.expires_at > now)
    }

    pub fn active_flash(&self, pitch: u8, now: Instant) -> Option<FlashKind> {
        self.flashes
            .iter()
            .find(|f| f.pitch == pitch && f.expires_at > now)
            .map(|f| f.kind)
    }

    pub fn is_target(&self, pitch: u8) -> bool {
        self.target_pitches.contains(&pitch)
    }
}

/// Computed screen rectangle for a single piano key.
#[derive(Debug, Clone, Copy)]
pub struct KeyRect {
    pub midi: u8,
    pub is_black: bool,
    pub rect: Rect,
}

/// Compute accurate 88-key piano geometry within `bounds`.
///
/// White keys are tiled evenly across `bounds.width()`, and each black key is
/// positioned centered on the boundary between its two adjacent white keys.
pub fn compute_keyboard_layout(bounds: Rect) -> Vec<KeyRect> {
    let white_w = bounds.width() / WHITE_KEY_COUNT as f32;
    let white_h = bounds.height();
    let black_w = white_w * 0.62;
    let black_h = white_h * 0.62;

    let mut keys = Vec::with_capacity((PIANO_MAX_MIDI - PIANO_MIN_MIDI + 1) as usize);
    let mut white_index: usize = 0;

    for midi in PIANO_MIN_MIDI..=PIANO_MAX_MIDI {
        if !is_black_key(midi) {
            let x0 = bounds.left() + white_index as f32 * white_w;
            let rect = Rect::from_min_size(Pos2::new(x0, bounds.top()), Vec2::new(white_w, white_h));
            keys.push(KeyRect {
                midi,
                is_black: false,
                rect,
            });
            white_index += 1;
        } else {
            // Black key sits on the boundary right after the previous white key.
            let seam_x = bounds.left() + white_index as f32 * white_w;
            let x0 = seam_x - black_w * 0.5;
            let rect = Rect::from_min_size(Pos2::new(x0, bounds.top()), Vec2::new(black_w, black_h));
            keys.push(KeyRect {
                midi,
                is_black: true,
                rect,
            });
        }
    }

    keys
}

/// Render the 88-key virtual piano keyboard.
pub fn draw_piano(ui: &mut Ui, highlights: &PianoHighlights, now: Instant) {
    let available = ui.available_size();
    let width = available.x.max(520.0);
    let height = available.y.clamp(150.0, 240.0);

    let (rect, _response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter_at(rect);

    let keys = compute_keyboard_layout(rect);

    // Colors
    let white_default = Color32::from_rgb(248, 248, 250);
    let white_border = Color32::from_rgb(65, 68, 76);
    let black_default = Color32::from_rgb(30, 33, 40);
    let black_border = Color32::from_rgb(15, 16, 20);

    let target_white_fill = Color32::from_rgb(96, 165, 250);
    let target_black_fill = Color32::from_rgb(37, 99, 235);
    let target_stroke = Stroke::new(2.0_f32, Color32::from_rgb(29, 78, 216));

    let correct_fill = Color32::from_rgb(34, 197, 94);
    let wrong_fill = Color32::from_rgb(239, 68, 68);

    // Pass 1: Draw all white keys first so black keys paint cleanly on top.
    for key in keys.iter().filter(|k| !k.is_black) {
        let flash = highlights.active_flash(key.midi, now);
        let is_target = highlights.is_target(key.midi);

        let (fill, stroke) = match flash {
            Some(FlashKind::Correct) => (correct_fill, Stroke::new(1.5_f32, Color32::from_rgb(21, 128, 61))),
            Some(FlashKind::Wrong) => (wrong_fill, Stroke::new(1.5_f32, Color32::from_rgb(185, 28, 28))),
            None if is_target => (target_white_fill, target_stroke),
            None => (white_default, Stroke::new(1.0_f32, white_border)),
        };

        painter.rect(
            key.rect,
            Rounding {
                nw: 0.0,
                ne: 0.0,
                sw: 3.0,
                se: 3.0,
            },
            fill,
            stroke,
        );

        // Label C notes (C1..C8) along the bottom for visual orientation.
        if key.midi % 12 == 0 {
            let label = midi_to_note_name(key.midi);
            let label_color = if is_target || flash.is_some() {
                Color32::WHITE
            } else {
                Color32::from_rgb(100, 105, 118)
            };
            painter.text(
                Pos2::new(key.rect.center().x, key.rect.bottom() - 8.0),
                Align2::CENTER_BOTTOM,
                label,
                FontId::proportional(10.0),
                label_color,
            );
        }
    }

    // Pass 2: Draw all black keys on top.
    for key in keys.iter().filter(|k| k.is_black) {
        let flash = highlights.active_flash(key.midi, now);
        let is_target = highlights.is_target(key.midi);

        let (fill, stroke) = match flash {
            Some(FlashKind::Correct) => (correct_fill, Stroke::new(1.5_f32, Color32::from_rgb(22, 163, 74))),
            Some(FlashKind::Wrong) => (wrong_fill, Stroke::new(1.5_f32, Color32::from_rgb(220, 38, 38))),
            None if is_target => (target_black_fill, Stroke::new(2.0_f32, Color32::from_rgb(147, 197, 253))),
            None => (black_default, Stroke::new(1.0_f32, black_border)),
        };

        painter.rect(
            key.rect,
            Rounding {
                nw: 0.0,
                ne: 0.0,
                sw: 2.5,
                se: 2.5,
            },
            fill,
            stroke,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_has_88_keys_with_52_white_and_36_black() {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 200.0));
        let keys = compute_keyboard_layout(bounds);

        assert_eq!(keys.len(), 88);
        let white_count = keys.iter().filter(|k| !k.is_black).count();
        let black_count = keys.iter().filter(|k| k.is_black).count();
        assert_eq!(white_count, 52);
        assert_eq!(black_count, 36);

        // Verify C#4 (61) sits centered on the seam between C4 (60) and D4 (62).
        let c4 = keys.iter().find(|k| k.midi == 60).unwrap();
        let cs4 = keys.iter().find(|k| k.midi == 61).unwrap();
        let d4 = keys.iter().find(|k| k.midi == 62).unwrap();
        assert!((c4.rect.right() - d4.rect.left()).abs() < 1e-3);
        assert!((cs4.rect.center().x - c4.rect.right()).abs() < 1e-3);

        // Verify no black key between E4 (64) and F4 (65): they touch directly.
        let e4 = keys.iter().find(|k| k.midi == 64).unwrap();
        let f4 = keys.iter().find(|k| k.midi == 65).unwrap();
        assert!((e4.rect.right() - f4.rect.left()).abs() < 1e-3);
    }

    #[test]
    fn flash_expires_after_300ms() {
        let start = Instant::now();
        let mut hl = PianoHighlights::default();
        hl.trigger_flash(60, FlashKind::Correct, start);

        assert_eq!(
            hl.active_flash(60, start + Duration::from_millis(150)),
            Some(FlashKind::Correct)
        );
        assert!(hl.has_active_flashes(start + Duration::from_millis(299)));

        let after = start + Duration::from_millis(301);
        assert_eq!(hl.active_flash(60, after), None);
        hl.prune_expired(after);
        assert!(!hl.has_active_flashes(after));
    }
}
