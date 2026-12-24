//! Falling notes "note highway" rendered above the 88-key piano keyboard.

use egui::{Align2, Button, Color32, FontFamily, FontId, Pos2, Rect, Rounding, Stroke, Ui, Vec2};

use crate::engine::game::GameEngine;
use crate::types::{is_black_key, midi_to_note_name, NoteStatus};
use crate::ui::anim::{
    ease_out_cubic, lerp_color, shake_offset_x, SHAKE_AMPLITUDE_PX, SHAKE_CYCLES, SHAKE_DURATION_S,
};
use crate::ui::piano::KeyRect;
use crate::ui::theme;

/// Default look-ahead window (ms) from top of highway to hit line.
pub const DEFAULT_LOOK_AHEAD_MS: f32 = 3000.0;
/// Minimum visual height of a falling note block in pixels.
pub const MIN_BLOCK_HEIGHT_PX: f32 = 18.0;
/// Duration of hit shrink + sparkle animation (ms).
const HIT_ANIM_MS: f32 = 260.0;
/// Duration of missed block fade-out after crossing miss threshold (ms).
const MISS_FADE_MS: f32 = 450.0;

/// Scroll velocity in pixels per millisecond.
pub fn pixels_per_ms(highway_height: f32, look_ahead_ms: f32) -> f32 {
    if highway_height <= 0.0 || look_ahead_ms <= 0.0 {
        return 0.0;
    }
    highway_height / look_ahead_ms
}

/// Pure timing math: compute the bottom Y coordinate of a falling block.
///
/// - When `time_until_hit_ms == 0.0`, the block's bottom edge sits exactly on the hit line (`highway_top + highway_height`).
/// - When `time_until_hit_ms == look_ahead_ms`, the block's bottom edge sits at `highway_top`.
pub fn block_y_bottom(
    highway_top: f32,
    highway_height: f32,
    time_until_hit_ms: f32,
    look_ahead_ms: f32,
) -> f32 {
    let hit_line_y = highway_top + highway_height;
    let px_per_ms = pixels_per_ms(highway_height, look_ahead_ms);
    hit_line_y - time_until_hit_ms * px_per_ms
}

/// Pure geometry math: compute `(top_y, bottom_y)` of a falling note block, or `None`
/// if it is outside the visible highway (plus `post_hit_tail_px` below the hit line).
#[allow(clippy::too_many_arguments)]
pub fn block_vertical_bounds(
    highway_top: f32,
    highway_height: f32,
    start_time_ms: i64,
    end_time_ms: i64,
    song_time_ms: i64,
    look_ahead_ms: f32,
    min_height_px: f32,
    post_hit_tail_px: f32,
) -> Option<(f32, f32)> {
    let time_until_hit_ms = (start_time_ms - song_time_ms) as f32;
    let px_per_ms = pixels_per_ms(highway_height, look_ahead_ms);
    if px_per_ms <= 0.0 {
        return None;
    }

    let bottom_y = block_y_bottom(highway_top, highway_height, time_until_hit_ms, look_ahead_ms);
    let duration_ms = (end_time_ms - start_time_ms).max(0) as f32;
    let height = (duration_ms * px_per_ms).max(min_height_px);
    let top_y = bottom_y - height;

    let hit_line_y = highway_top + highway_height;
    if bottom_y < highway_top || top_y > hit_line_y + post_hit_tail_px {
        return None;
    }

    Some((top_y, bottom_y))
}

/// Color per hand (split at Middle C = MIDI 60): left hand blue, right hand green.
fn block_base_color(pitch: u8) -> Color32 {
    let black = is_black_key(pitch);
    if pitch < 60 {
        if black {
            Color32::from_rgb(0x56, 0x7c, 0xd4)
        } else {
            theme::ACCENT // #7aa2f7
        }
    } else if black {
        Color32::from_rgb(0x6c, 0xaa, 0x5c)
    } else {
        theme::SUCCESS // #9ece6a
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultsAction {
    None,
    PlayAgain,
    SwitchToPractice,
}

/// Paint the note highway background, lane guides, falling blocks, hit effects, and hit line.
pub fn paint_highway(
    ui: &mut Ui,
    highway_rect: Rect,
    keys: &[KeyRect],
    game: Option<&GameEngine>,
    is_running: bool,
    is_demo: bool,
    look_ahead_ms: f32,
) -> ResultsAction {
    let painter = ui.painter_at(highway_rect);

    // Dark recessed highway backdrop
    let rounding = Rounding {
        nw: 8.0,
        ne: 8.0,
        sw: 0.0,
        se: 0.0,
    };
    painter.rect(
        highway_rect,
        rounding,
        Color32::from_rgb(0x16, 0x17, 0x24),
        Stroke::new(1.0_f32, theme::BORDER),
    );

    // Subtle vertical octave guide lines aligned to C keys (C1..C8) and faint black-key lanes.
    for key in keys {
        if key.is_black {
            let lane = Rect::from_min_max(
                Pos2::new(key.rect.left(), highway_rect.top() + 1.0),
                Pos2::new(key.rect.right(), highway_rect.bottom()),
            );
            painter.rect_filled(
                lane,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(0x0c, 0x0d, 0x16, 75),
            );
        } else if key.midi % 12 == 0 {
            let x = key.rect.left();
            painter.line_segment(
                [
                    Pos2::new(x, highway_rect.top() + 1.0),
                    Pos2::new(x, highway_rect.bottom()),
                ],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0x3b, 0x3f, 0x54, 90)),
            );
        }
    }

    // Subtle horizontal beat reference bands (every 25% of highway height).
    for step in 1..4 {
        let y = highway_rect.top() + highway_rect.height() * (step as f32 / 4.0);
        painter.line_segment(
            [
                Pos2::new(highway_rect.left() + 1.0, y),
                Pos2::new(highway_rect.right() - 1.0, y),
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0x3b, 0x3f, 0x54, 42)),
        );
    }

    let hit_line_y = highway_rect.bottom() - 1.5;

    if let Some(game) = game {
        let song_ms = game.song_time_ms();
        let visual_ms = game.visual_time_ms();
        let active_idx = game.active_step_index();
        let px_per_ms = pixels_per_ms(highway_rect.height(), look_ahead_ms);
        let miss_tail_px = px_per_ms * MISS_FADE_MS + 40.0;

        for (step_idx, gstep) in game.steps().iter().enumerate() {
            let status = gstep.status();
            let is_active = active_idx == Some(step_idx);

            // Compute fade/shrink progress using monotonic visual_time_ms so animations
            // always complete smoothly even when song_time_ms pauses in Wait-for-Note mode.
            let (hit_progress, miss_progress) = match (status.clone(), gstep.resolved_at_visual_ms) {
                (NoteStatus::Hit, Some(res_ms)) => {
                    let elapsed = (visual_ms - res_ms).max(0) as f32;
                    if elapsed >= HIT_ANIM_MS {
                        continue;
                    }
                    (Some((elapsed / HIT_ANIM_MS).clamp(0.0, 1.0)), None)
                }
                (NoteStatus::Missed, Some(res_ms)) => {
                    let elapsed = (visual_ms - res_ms).max(0) as f32;
                    if elapsed >= MISS_FADE_MS {
                        continue;
                    }
                    (None, Some((elapsed / MISS_FADE_MS).clamp(0.0, 1.0)))
                }
                _ => (None, None),
            };

            // Horizontal shake on wrong hit (shared shake_offset_x helper).
            let (shake_x, wrong_tint) = match gstep.wrong_shake_at_visual_ms {
                Some(shake_ms) => {
                    let elapsed_s = (visual_ms - shake_ms) as f64 / 1000.0;
                    if (0.0..SHAKE_DURATION_S).contains(&elapsed_s) {
                        let dx = shake_offset_x(
                            elapsed_s,
                            SHAKE_DURATION_S,
                            SHAKE_AMPLITUDE_PX,
                            SHAKE_CYCLES,
                        );
                        let tint = 1.0 - (elapsed_s / SHAKE_DURATION_S) as f32;
                        (dx, tint)
                    } else {
                        (0.0, 0.0)
                    }
                }
                None => (0.0, 0.0),
            };

            let required_pitch = gstep.practice.required_pitch();

            for pn in &gstep.practice.notes {
                let Some(key) = keys.iter().find(|k| k.midi == pn.target.pitch) else {
                    continue;
                };

                let Some((top_y, bottom_y)) = block_vertical_bounds(
                    highway_rect.top(),
                    highway_rect.height(),
                    pn.target.start_time_ms as i64,
                    pn.target.end_time_ms as i64,
                    song_ms,
                    look_ahead_ms,
                    MIN_BLOCK_HEIGHT_PX,
                    miss_tail_px,
                ) else {
                    continue;
                };

                let x_inset = 1.0_f32;
                let mut rect = Rect::from_min_max(
                    Pos2::new(key.rect.left() + x_inset + shake_x, top_y),
                    Pos2::new(key.rect.right() - x_inset + shake_x, bottom_y),
                );

                let mut color = block_base_color(pn.target.pitch);
                let mut alpha: f32 = 205.0;

                if wrong_tint > 0.01 {
                    color = lerp_color(color, theme::ERROR, wrong_tint * 0.9);
                }

                if let Some(p) = hit_progress {
                    color = lerp_color(color, theme::SUCCESS, 0.95);
                    let eased = ease_out_cubic(p);
                    let shrink_x = rect.width() * 0.35 * eased;
                    let shrink_y = rect.height() * 0.35 * eased;
                    rect = rect.shrink2(Vec2::new(shrink_x, shrink_y));
                    alpha = (1.0 - p) * 235.0;

                    // Expanding sparkle ring at the hit line.
                    if Some(pn.target.pitch) == required_pitch || is_demo {
                        let ring_center = Pos2::new(key.rect.center().x, hit_line_y - 2.0);
                        let radius = 6.0 + 24.0 * eased;
                        let ring_alpha = ((1.0 - p) * 200.0).round() as u8;
                        painter.circle_stroke(
                            ring_center,
                            radius,
                            Stroke::new(
                                2.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    theme::SUCCESS.r(),
                                    theme::SUCCESS.g(),
                                    theme::SUCCESS.b(),
                                    ring_alpha,
                                ),
                            ),
                        );
                    }
                } else if let Some(p) = miss_progress {
                    color = lerp_color(theme::MISSED, theme::ERROR, p);
                    alpha = (1.0 - p) * 195.0;
                }

                let fill = Color32::from_rgba_unmultiplied(
                    color.r(),
                    color.g(),
                    color.b(),
                    alpha.clamp(0.0, 255.0).round() as u8,
                );

                let stroke = if is_active && hit_progress.is_none() && miss_progress.is_none() {
                    let glow_alpha = if game.is_waiting_for_hit() { 155u8 } else { 110u8 };
                    painter.rect_stroke(
                        rect.expand(2.0),
                        Rounding::same(6.5),
                        Stroke::new(
                            2.5_f32,
                            Color32::from_rgba_unmultiplied(
                                color.r(),
                                color.g(),
                                color.b(),
                                glow_alpha,
                            ),
                        ),
                    );
                    Stroke::new(1.8_f32, Color32::from_rgb(0xf2, 0xf5, 0xff))
                } else {
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(
                            0xff,
                            0xff,
                            0xff,
                            (alpha * 0.35).clamp(0.0, 255.0).round() as u8,
                        ),
                    )
                };

                painter.rect(rect, Rounding::same(5.0), fill, stroke);

                if rect.height() >= 22.0 && rect.width() >= 14.0 && alpha > 90.0 {
                    painter.text(
                        Pos2::new(rect.center().x, rect.bottom() - 4.0),
                        Align2::CENTER_BOTTOM,
                        midi_to_note_name(pn.target.pitch),
                        FontId::new(9.5, FontFamily::Monospace),
                        Color32::from_rgba_unmultiplied(0x16, 0x16, 0x22, alpha.round() as u8),
                    );
                }
            }
        }

        // Contextual highway HUD hints
        if is_demo {
            let badge_rect = Rect::from_min_size(
                Pos2::new(highway_rect.right() - 172.0, highway_rect.top() + 12.0),
                Vec2::new(158.0, 26.0),
            );
            painter.rect(
                badge_rect,
                Rounding::same(6.0),
                Color32::from_rgba_unmultiplied(0x9e, 0xce, 0x6a, 34),
                Stroke::new(1.0_f32, theme::SUCCESS),
            );
            painter.text(
                badge_rect.center(),
                Align2::CENTER_CENTER,
                "AUTO-PLAY DEMO",
                FontId::new(11.5, FontFamily::Monospace),
                theme::SUCCESS,
            );
        } else if is_running && game.is_waiting_for_hit() {
            if let Some(idx) = game.active_step_index() {
                if let Some(req) = game.steps()[idx].practice.required_pitch() {
                    let note_name = midi_to_note_name(req);
                    let pill_rect = Rect::from_center_size(
                        Pos2::new(highway_rect.center().x, highway_rect.top() + 24.0),
                        Vec2::new(210.0, 28.0),
                    );
                    painter.rect(
                        pill_rect,
                        Rounding::same(14.0),
                        Color32::from_rgba_unmultiplied(0x7a, 0xa2, 0xf7, 36),
                        Stroke::new(1.0_f32, theme::ACCENT),
                    );
                    painter.text(
                        pill_rect.center(),
                        Align2::CENTER_CENTER,
                        format!("Play {note_name} to continue"),
                        FontId::new(12.5, FontFamily::Monospace),
                        theme::ACCENT_HOVER,
                    );
                }
            }
        } else if !is_running && !game.should_show_results() && game.resolved_steps() == 0 {
            painter.text(
                Pos2::new(highway_rect.center().x, highway_rect.top() + 26.0),
                Align2::CENTER_CENTER,
                "Press Start Game to play (pauses on each note) or Play Demo to listen",
                FontId::proportional(13.5),
                theme::TEXT_MUTED,
            );
        }
    } else {
        painter.text(
            highway_rect.center(),
            Align2::CENTER_CENTER,
            "Load an audio file to play Falling Notes mode",
            FontId::proportional(15.0),
            theme::TEXT_MUTED,
        );
    }

    // Glowing horizontal hit line at the highway/keyboard boundary.
    let line_color = if is_demo { theme::SUCCESS } else { theme::ACCENT };
    painter.line_segment(
        [
            Pos2::new(highway_rect.left() + 1.0, hit_line_y),
            Pos2::new(highway_rect.right() - 1.0, hit_line_y),
        ],
        Stroke::new(
            4.0_f32,
            Color32::from_rgba_unmultiplied(line_color.r(), line_color.g(), line_color.b(), 65),
        ),
    );
    painter.line_segment(
        [
            Pos2::new(highway_rect.left() + 1.0, hit_line_y),
            Pos2::new(highway_rect.right() - 1.0, hit_line_y),
        ],
        Stroke::new(1.5_f32, line_color),
    );

    // End-of-game results card overlay (for player runs, not Demo Auto-Play).
    if !is_demo {
        if let Some(game) = game {
            if game.should_show_results() {
                return draw_results_overlay(ui, highway_rect, game);
            }
        }
    }

    ResultsAction::None
}

fn draw_results_overlay(ui: &mut Ui, highway_rect: Rect, game: &GameEngine) -> ResultsAction {
    let mut action = ResultsAction::None;

    ui.painter().rect_filled(
        highway_rect,
        Rounding::same(8.0),
        Color32::from_rgba_unmultiplied(0x14, 0x15, 0x20, 185),
    );

    let card_size = Vec2::new(360.0, 200.0);
    let card_rect = Rect::from_center_size(highway_rect.center(), card_size);

    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(card_rect), |ui| {
        egui::Frame::none()
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.2_f32, theme::ACCENT))
            .rounding(Rounding::same(12.0))
            .inner_margin(egui::Margin::symmetric(24.0, 18.0))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new("Game Complete")
                            .strong()
                            .size(20.0)
                            .color(theme::TEXT),
                    );
                    ui.add_space(12.0);

                    let acc = game.accuracy_percent();
                    let acc_color = if acc >= 80.0 {
                        theme::SUCCESS
                    } else if acc >= 50.0 {
                        theme::MISSED
                    } else {
                        theme::ERROR
                    };

                    ui.label(
                        egui::RichText::new(format!("{acc:.1}%"))
                            .font(FontId::new(34.0, FontFamily::Monospace))
                            .color(acc_color)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "Score: {}/{}   ·   Skipped: {}",
                            game.hits(),
                            game.total_steps(),
                            game.misses()
                        ))
                        .font(FontId::new(13.5, FontFamily::Monospace))
                        .color(theme::TEXT_MUTED),
                    );

                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        let play_btn = Button::new(
                            egui::RichText::new("Play Again")
                                .color(theme::TEXT_ON_ACCENT)
                                .strong()
                                .size(13.5),
                        )
                        .fill(theme::ACCENT)
                        .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                        .rounding(Rounding::same(theme::BUTTON_ROUNDING))
                        .min_size(Vec2::new(115.0, 34.0));

                        if ui.add(play_btn).clicked() {
                            action = ResultsAction::PlayAgain;
                        }

                        ui.add_space(8.0);

                        let switch_btn = Button::new(
                            egui::RichText::new("Practice Mode")
                                .color(theme::TEXT)
                                .size(13.0),
                        )
                        .fill(theme::SURFACE)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .rounding(Rounding::same(theme::BUTTON_ROUNDING))
                        .min_size(Vec2::new(125.0, 34.0));

                        if ui.add(switch_btn).clicked() {
                            action = ResultsAction::SwitchToPractice;
                        }
                    });
                });
            });
    });

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_y_bottom_maps_look_ahead_and_hit_line_linearly() {
        let top = 50.0;
        let height = 300.0;
        let look_ahead = 3000.0;

        let at_hit = block_y_bottom(top, height, 0.0, look_ahead);
        assert!((at_hit - 350.0).abs() < 1e-4);

        let at_top = block_y_bottom(top, height, look_ahead, look_ahead);
        assert!((at_top - 50.0).abs() < 1e-4);

        let at_mid = block_y_bottom(top, height, 1500.0, look_ahead);
        assert!((at_mid - 200.0).abs() < 1e-4);

        assert!((pixels_per_ms(height, look_ahead) - 0.1).abs() < 1e-6);
    }

    #[test]
    fn block_vertical_bounds_scales_duration_and_clamps_minimum_height() {
        let top = 0.0;
        let height = 300.0;
        let look_ahead = 3000.0;

        let (t, b) =
            block_vertical_bounds(top, height, 2500, 3000, 1000, look_ahead, 18.0, 50.0).unwrap();
        assert!((b - 150.0).abs() < 1e-4);
        assert!((b - t - 50.0).abs() < 1e-4);

        let (t_short, b_short) =
            block_vertical_bounds(top, height, 2500, 2550, 1000, look_ahead, 18.0, 50.0).unwrap();
        assert!((b_short - t_short - 18.0).abs() < 1e-4);

        assert!(
            block_vertical_bounds(top, height, 5000, 5500, 1000, look_ahead, 18.0, 50.0).is_none()
        );
    }
}
