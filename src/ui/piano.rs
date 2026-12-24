//! Virtual 88-key piano keyboard (A0–C8, MIDI 21–108) rendered with `egui`.

use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Sense, Stroke, Ui, Vec2};

use crate::types::{is_black_key, midi_to_note_name, PIANO_MAX_MIDI, PIANO_MIN_MIDI};
use crate::ui::anim::{ease_out_cubic, lerp_color, FlashKind, PianoAnimState, POPUP_DURATION_S};
use crate::ui::theme;

/// Number of white keys on an 88-key piano (A0..=C8).
pub const WHITE_KEY_COUNT: usize = 52;
/// Ratio of black key width to white key width (~60%).
pub const BLACK_KEY_WIDTH_RATIO: f32 = 0.60;
/// Ratio of black key height to white key height (~60%).
pub const BLACK_KEY_HEIGHT_RATIO: f32 = 0.60;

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
    let black_w = white_w * BLACK_KEY_WIDTH_RATIO;
    let black_h = white_h * BLACK_KEY_HEIGHT_RATIO;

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
            // Black key sits on the seam right after the previous white key.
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

/// Render the 88-key virtual piano keyboard inside `rect` using time-based animations.
pub fn paint_piano_in_rect(ui: &Ui, rect: Rect, anim: &PianoAnimState, now_s: f64) {
    let painter = ui.painter();

    // Subtle dark keyboard bed & outer border.
    let bed_rect = rect.expand2(Vec2::new(4.0, 4.0));
    painter.rect(
        bed_rect,
        Rounding::same(8.0),
        Color32::from_rgb(0x14, 0x15, 0x20),
        Stroke::new(1.0_f32, theme::BORDER),
    );

    let keys = compute_keyboard_layout(rect);

    // Realistic dark-mode piano tones
    let white_base = Color32::from_rgb(0xf2, 0xf3, 0xf7);
    let white_pressed = Color32::from_rgb(0xd4, 0xd8, 0xe6);
    let white_border = Color32::from_rgb(0x4a, 0x4e, 0x62);
    let white_lip_shadow = Color32::from_rgba_unmultiplied(0x14, 0x15, 0x20, 45);

    let black_base = Color32::from_rgb(0x20, 0x22, 0x2e);
    let black_pressed = Color32::from_rgb(0x36, 0x3a, 0x4f);
    let black_border = Color32::from_rgb(0x0d, 0x0e, 0x15);
    let black_top_sheen = Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 22);
    let black_drop_shadow = Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 85);

    let target_white = theme::ACCENT;
    let target_black = theme::ACCENT_DARK;

    // Pass 1: White keys
    for key in keys.iter().filter(|k| !k.is_black) {
        let key_state = anim.keys.get(&key.midi);
        let target_w = key_state.map(|s| s.target_weight(now_s)).unwrap_or(0.0);
        let flash = key_state.and_then(|s| s.active_flash(now_s));
        let shake_x = key_state.map(|s| s.shake_x(now_s)).unwrap_or(0.0);
        let pressed = key_state.map(|s| s.is_pressed(now_s)).unwrap_or(false);

        let mut fill = if pressed { white_pressed } else { white_base };
        if target_w > 0.001 {
            fill = lerp_color(fill, target_white, target_w * 0.78);
        }
        let mut stroke = if target_w > 0.2 {
            Stroke::new(1.5_f32, lerp_color(white_border, theme::ACCENT, target_w))
        } else {
            Stroke::new(1.0_f32, white_border)
        };

        let mut glow: Option<(Color32, f32)> = None;
        if let Some((kind, intensity)) = flash {
            fill = lerp_color(fill, kind.color(), intensity * 0.90);
            stroke = Stroke::new(1.8_f32, lerp_color(white_border, kind.color(), intensity));
            if kind == FlashKind::Correct {
                glow = Some((theme::SUCCESS, intensity));
            }
        }

        let y_shift = if pressed { 2.0 } else { 0.0 };
        let mut draw_rect = key.rect.translate(Vec2::new(shake_x, y_shift));
        if let Some((_, intensity)) = glow {
            draw_rect = draw_rect.expand(1.5 * intensity);
        }

        let rounding = Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: 3.5,
            se: 3.5,
        };

        painter.rect(draw_rect, rounding, fill, stroke);

        // Subtle bottom lip shadow for 3D depth (reduced when pressed).
        if !pressed {
            let lip = Rect::from_min_max(
                Pos2::new(draw_rect.left() + 1.0, draw_rect.bottom() - 5.0),
                Pos2::new(draw_rect.right() - 1.0, draw_rect.bottom() - 1.0),
            );
            painter.rect_filled(lip, Rounding::same(2.0), white_lip_shadow);
        }

        // Subtle green outer glow on correct hit.
        if let Some((glow_col, intensity)) = glow {
            let alpha = (intensity * 110.0).round() as u8;
            painter.rect_stroke(
                draw_rect.expand(2.0),
                rounding,
                Stroke::new(
                    2.5_f32,
                    Color32::from_rgba_unmultiplied(glow_col.r(), glow_col.g(), glow_col.b(), alpha),
                ),
            );
        }

        // Subtle C1..C8 octave labels at the bottom of white C keys.
        if key.midi % 12 == 0 {
            let label = midi_to_note_name(key.midi);
            let label_color = if target_w > 0.45 || flash.is_some() {
                Color32::from_rgb(0x16, 0x16, 0x22)
            } else {
                Color32::from_rgb(0x6e, 0x73, 0x8d)
            };
            painter.text(
                Pos2::new(draw_rect.center().x, draw_rect.bottom() - 7.0),
                Align2::CENTER_BOTTOM,
                label,
                FontId::proportional(10.0),
                label_color,
            );
        }
    }

    // Subtle fallboard shadow along the top edge of the white keys.
    let top_shadow = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 6.0));
    painter.rect_filled(
        top_shadow,
        Rounding::ZERO,
        Color32::from_rgba_unmultiplied(0x0b, 0x0c, 0x12, 70),
    );

    // Pass 2: Black keys on top
    for key in keys.iter().filter(|k| k.is_black) {
        let key_state = anim.keys.get(&key.midi);
        let target_w = key_state.map(|s| s.target_weight(now_s)).unwrap_or(0.0);
        let flash = key_state.and_then(|s| s.active_flash(now_s));
        let shake_x = key_state.map(|s| s.shake_x(now_s)).unwrap_or(0.0);
        let pressed = key_state.map(|s| s.is_pressed(now_s)).unwrap_or(false);

        let mut fill = if pressed { black_pressed } else { black_base };
        if target_w > 0.001 {
            fill = lerp_color(fill, target_black, target_w * 0.90);
        }
        let mut stroke = if target_w > 0.2 {
            Stroke::new(1.8_f32, lerp_color(black_border, theme::ACCENT_HOVER, target_w))
        } else {
            Stroke::new(1.0_f32, black_border)
        };

        let mut glow: Option<(Color32, f32)> = None;
        if let Some((kind, intensity)) = flash {
            fill = lerp_color(fill, kind.color(), intensity * 0.92);
            stroke = Stroke::new(1.8_f32, lerp_color(black_border, kind.color(), intensity));
            if kind == FlashKind::Correct {
                glow = Some((theme::SUCCESS, intensity));
            }
        }

        let y_shift = if pressed { 1.5 } else { 0.0 };
        let mut draw_rect = key.rect.translate(Vec2::new(shake_x, y_shift));
        if let Some((_, intensity)) = glow {
            draw_rect = draw_rect.expand(1.2 * intensity);
        }

        let rounding = Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: 3.0,
            se: 3.0,
        };

        // Drop shadow cast onto white keys.
        let shadow_rect = draw_rect.translate(Vec2::new(1.5, 3.0));
        painter.rect_filled(shadow_rect, rounding, black_drop_shadow);

        painter.rect(draw_rect, rounding, fill, stroke);

        // Subtle inner bevel sheen along lower edge of black key.
        let sheen = Rect::from_min_max(
            Pos2::new(draw_rect.left() + 2.0, draw_rect.top() + 3.0),
            Pos2::new(draw_rect.right() - 2.0, draw_rect.bottom() - 6.0),
        );
        if sheen.height() > 2.0 && sheen.width() > 2.0 {
            painter.rect_filled(sheen, Rounding::same(1.5), black_top_sheen);
        }

        if let Some((glow_col, intensity)) = glow {
            let alpha = (intensity * 130.0).round() as u8;
            painter.rect_stroke(
                draw_rect.expand(1.8),
                rounding,
                Stroke::new(
                    2.2_f32,
                    Color32::from_rgba_unmultiplied(glow_col.r(), glow_col.g(), glow_col.b(), alpha),
                ),
            );
        }
    }

    // Pass 3: Floating hit popups ("✓ +1") rising smoothly above struck keys.
    for popup in &anim.popups {
        let elapsed = now_s - popup.start_time;
        if !(0.0..POPUP_DURATION_S).contains(&elapsed) {
            continue;
        }
        let Some(key) = keys.iter().find(|k| k.midi == popup.pitch) else {
            continue;
        };
        let progress = (elapsed / POPUP_DURATION_S) as f32;
        let eased = ease_out_cubic(progress);
        let y_rise = 34.0 * eased;
        let alpha = ((1.0 - progress).clamp(0.0, 1.0) * 255.0).round() as u8;
        let color = Color32::from_rgba_unmultiplied(
            popup.color.r(),
            popup.color.g(),
            popup.color.b(),
            alpha,
        );

        let anchor = Pos2::new(key.rect.center().x, key.rect.top() - 6.0 - y_rise);
        painter.text(
            anchor,
            Align2::CENTER_BOTTOM,
            &popup.text,
            FontId::proportional(15.0),
            color,
        );
    }
}

/// Allocate space in `ui`, render the 88-key keyboard centered, and return its key `Rect`.
pub fn draw_piano(ui: &mut Ui, anim: &PianoAnimState, now_s: f64, desired_height: f32) -> Rect {
    let avail = ui.available_size();
    let width = (avail.x - 16.0).max(520.0);
    let height = desired_height.clamp(130.0, 320.0);

    let (rect, _response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    paint_piano_in_rect(ui, rect, anim, now_s);
    rect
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

        // Verify black key proportions (~60% width & height).
        let c4 = keys.iter().find(|k| k.midi == 60).unwrap();
        let cs4 = keys.iter().find(|k| k.midi == 61).unwrap();
        let d4 = keys.iter().find(|k| k.midi == 62).unwrap();
        assert!((cs4.rect.width() / c4.rect.width() - 0.60).abs() < 1e-3);
        assert!((cs4.rect.height() / c4.rect.height() - 0.60).abs() < 1e-3);

        // Verify C#4 sits centered on the seam between C4 and D4.
        assert!((c4.rect.right() - d4.rect.left()).abs() < 1e-3);
        assert!((cs4.rect.center().x - c4.rect.right()).abs() < 1e-3);

        // Verify no black key between E4 (64) and F4 (65).
        let e4 = keys.iter().find(|k| k.midi == 64).unwrap();
        let f4 = keys.iter().find(|k| k.midi == 65).unwrap();
        assert!((e4.rect.right() - f4.rect.left()).abs() < 1e-3);
    }
}
