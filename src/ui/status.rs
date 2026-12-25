//! Polished dark-mode top bar (with Practice/Game mode toggle & Piano Isolation toggle)
//! and jitter-free bottom status bar with fixed-position transport controls.

use egui::{
    Align, Button, Color32, FontFamily, FontId, Layout, ProgressBar, RichText, Rounding, Stroke,
    TextWrapMode, Ui, Vec2,
};

use crate::types::{midi_to_note_name, AppMode, AppState};
use crate::ui::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopBarAction {
    None,
    LoadFile,
    SelectMode(AppMode),
    TogglePianoIsolation(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusBarAction {
    None,
    StartSession,
    StopSession,
    StartDemo,
    StopDemo,
    Skip,
    Restart,
    ToggleSemitoneTolerance(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackOutcome {
    Correct,
    Wrong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastFeedback {
    pub pitch: u8,
    pub outcome: FeedbackOutcome,
}

/// Format duration in seconds as `MM:SS`.
pub fn format_duration(duration_secs: f32) -> String {
    let total_secs = duration_secs.max(0.0).round() as u64;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

/// Format active target or playing pitches compactly so the readout stays concise and legible.
pub fn format_target_notes(pitches: &[u8]) -> String {
    if pitches.is_empty() {
        return "—".to_string();
    }
    if pitches.len() == 1 {
        return midi_to_note_name(pitches[0]);
    }
    if pitches.len() <= 3 {
        let names: Vec<String> = pitches.iter().map(|&p| midi_to_note_name(p)).collect();
        return names.join(" · ");
    }
    let first_two: Vec<String> = pitches.iter().take(2).map(|&p| midi_to_note_name(p)).collect();
    let highest = midi_to_note_name(*pitches.iter().max().unwrap());
    format!("{} · … · {highest}", first_two.join(" · "))
}

fn primary_button(label: &str) -> Button<'_> {
    Button::new(
        RichText::new(label)
            .color(theme::TEXT_ON_ACCENT)
            .strong()
            .size(13.5),
    )
    .fill(theme::ACCENT)
    .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
    .rounding(Rounding::same(theme::BUTTON_ROUNDING))
    .min_size(Vec2::new(112.0, 34.0))
}

fn demo_button(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).color(theme::SUCCESS).strong().size(13.0))
        .fill(Color32::from_rgba_unmultiplied(0x9e, 0xce, 0x6a, 28))
        .stroke(Stroke::new(1.0_f32, theme::SUCCESS))
        .rounding(Rounding::same(theme::BUTTON_ROUNDING))
        .min_size(Vec2::new(104.0, 34.0))
}

fn danger_button(label: &str) -> Button<'_> {
    Button::new(
        RichText::new(label)
            .color(theme::TEXT_ON_ACCENT)
            .strong()
            .size(13.5),
    )
    .fill(theme::ERROR)
    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0xff, 0x99, 0xac)))
    .rounding(Rounding::same(theme::BUTTON_ROUNDING))
    .min_size(Vec2::new(104.0, 34.0))
}

fn secondary_button(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).color(theme::TEXT).size(13.0))
        .fill(theme::SURFACE)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .rounding(Rounding::same(theme::BUTTON_ROUNDING))
        .min_size(Vec2::new(72.0, 34.0))
}

fn mode_tab_button(label: &str, selected: bool) -> Button<'_> {
    if selected {
        Button::new(
            RichText::new(label)
                .color(theme::TEXT_ON_ACCENT)
                .strong()
                .size(12.5),
        )
        .fill(theme::ACCENT)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(74.0, 26.0))
    } else {
        Button::new(RichText::new(label).color(theme::TEXT_MUTED).size(12.5))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .rounding(Rounding::same(6.0))
            .min_size(Vec2::new(74.0, 26.0))
    }
}

/// Draw top bar: app title, Practice/Game mode toggle, Load Audio button, AI Piano Isolation toggle,
/// file metadata, and analysis stage progress bar.
#[allow(clippy::too_many_arguments)]
pub fn draw_top_bar(
    ui: &mut Ui,
    state: &AppState,
    mode: AppMode,
    isolate_piano: bool,
    is_demo_playing: bool,
    is_waiting_for_hit: bool,
    file_name: Option<&str>,
    duration_secs: Option<f32>,
    analysis_stage: &str,
    transcription_progress: f32,
    note_count: usize,
) -> TopBarAction {
    let mut action = TopBarAction::None;
    let busy = matches!(state, AppState::LoadingAudio | AppState::Transcribing);

    theme::panel_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Piano Trainer")
                    .strong()
                    .size(18.0)
                    .color(theme::TEXT),
            );

            ui.add_space(10.0);

            // Practice vs Game segmented mode toggle
            egui::Frame::none()
                .fill(theme::SURFACE)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .rounding(Rounding::same(8.0))
                .inner_margin(egui::Margin::same(3.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if ui
                            .add(mode_tab_button("Practice", mode == AppMode::Practice))
                            .clicked()
                            && mode != AppMode::Practice
                        {
                            action = TopBarAction::SelectMode(AppMode::Practice);
                        }
                        if ui
                            .add(mode_tab_button("Game", mode == AppMode::Game))
                            .clicked()
                            && mode != AppMode::Game
                        {
                            action = TopBarAction::SelectMode(AppMode::Game);
                        }
                    });
                });

            ui.add_space(10.0);

            if ui.add_enabled(!busy, primary_button("Load Audio")).clicked() {
                action = TopBarAction::LoadFile;
            }

            ui.add_space(6.0);

            let mut iso = isolate_piano;
            if ui
                .add_enabled(!busy, egui::Checkbox::new(&mut iso, "AI Piano Isolation"))
                .on_hover_text(
                    "Use HTDemucs neural stem separation to strip vocals, drums, and bass before transcribing piano (slower, much more accurate on full songs)",
                )
                .changed()
            {
                action = TopBarAction::TogglePianoIsolation(iso);
            }

            ui.add_space(6.0);

            match (file_name, duration_secs) {
                (Some(name), Some(dur)) => {
                    egui::Frame::none()
                        .fill(theme::SURFACE)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(name).color(theme::TEXT).size(12.5),
                                    )
                                    .wrap_mode(TextWrapMode::Truncate),
                                );
                                ui.label(RichText::new("·").color(theme::TEXT_MUTED));
                                ui.label(
                                    RichText::new(format_duration(dur))
                                        .font(FontId::new(12.0, FontFamily::Monospace))
                                        .color(theme::TEXT_MUTED),
                                );
                            });
                        });
                }
                (Some(name), None) => {
                    ui.label(RichText::new(name).color(theme::TEXT).size(12.5));
                }
                _ => {
                    ui.label(
                        RichText::new("WAV, MP3, or FLAC")
                            .color(theme::TEXT_MUTED)
                            .size(12.0),
                    );
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                draw_status_pill(
                    ui,
                    state,
                    mode,
                    is_demo_playing,
                    is_waiting_for_hit,
                    transcription_progress,
                    note_count,
                );
            });
        });

        if matches!(state, AppState::Transcribing) {
            ui.add_space(8.0);
            let frac = transcription_progress.clamp(0.0, 1.0);
            let pct = (frac * 100.0).round() as u32;
            let stage_label = if analysis_stage.is_empty() {
                "Analyzing audio..."
            } else {
                analysis_stage
            };
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{stage_label} ({pct}%)"))
                        .color(theme::ACCENT)
                        .size(12.5),
                );
                ui.add_space(8.0);
                ui.add(
                    ProgressBar::new(frac)
                        .fill(theme::ACCENT)
                        .desired_height(10.0)
                        .rounding(Rounding::same(5.0))
                        .animate(true),
                );
            });
        } else if let AppState::Error(msg) = state {
            ui.add_space(8.0);
            egui::Frame::none()
                .fill(Color32::from_rgba_unmultiplied(0xf7, 0x76, 0x8e, 28))
                .stroke(Stroke::new(1.0_f32, theme::ERROR))
                .rounding(Rounding::same(6.0))
                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.label(RichText::new(msg).color(theme::ERROR).size(12.5));
                });
        }
    });

    action
}

fn draw_status_pill(
    ui: &mut Ui,
    state: &AppState,
    mode: AppMode,
    is_demo_playing: bool,
    is_waiting_for_hit: bool,
    transcription_progress: f32,
    note_count: usize,
) {
    let (label, color) = if is_demo_playing {
        ("Demo Playing".to_string(), theme::SUCCESS)
    } else {
        match state {
            AppState::Idle => ("Idle".to_string(), theme::TEXT_MUTED),
            AppState::LoadingAudio => ("Decoding...".to_string(), theme::ACCENT),
            AppState::Transcribing => {
                let pct = (transcription_progress.clamp(0.0, 1.0) * 100.0).round() as u32;
                (format!("Analyzing {pct}%"), theme::ACCENT)
            }
            AppState::ReadyToPractice => (format!("Ready · {note_count} notes"), theme::SUCCESS),
            AppState::Practicing => match mode {
                AppMode::Practice => ("Listening".to_string(), theme::ACCENT),
                AppMode::Game if is_waiting_for_hit => {
                    ("Waiting for note".to_string(), theme::ACCENT)
                }
                AppMode::Game => ("Playing".to_string(), theme::SUCCESS),
            },
            AppState::Error(_) => ("Error".to_string(), theme::ERROR),
        }
    };

    egui::Frame::none()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            26,
        ))
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120),
        ))
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if matches!(state, AppState::LoadingAudio | AppState::Transcribing) {
                    ui.spinner();
                }
                ui.label(RichText::new(label).color(color).size(12.0).strong());
            });
        });
}

/// Information passed to the bottom status bar.
pub struct StatusBarView<'a> {
    pub state: &'a AppState,
    pub mode: AppMode,
    pub is_demo_playing: bool,
    pub demo_engine_label: Option<&'a str>,
    pub target_pitches: &'a [u8],
    pub hits: usize,
    pub total_steps: usize,
    pub progress_steps: usize,
    pub completed: bool,
    pub last_feedback: Option<LastFeedback>,
    pub allow_semitone_tolerance: bool,
    pub score_scale: f32,
}

/// Draw bottom status bar with FIXED-POSITION controls on the left so buttons NEVER shift
/// when note names, chords, or score animations change.
pub fn draw_status_bar(ui: &mut Ui, view: &StatusBarView<'_>) -> StatusBarAction {
    let mut action = StatusBarAction::None;

    let can_start = matches!(
        view.state,
        AppState::ReadyToPractice | AppState::Practicing | AppState::Error(_)
    ) && view.total_steps > 0;
    let is_active = matches!(view.state, AppState::Practicing);

    theme::panel_frame().show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            // 1. FIXED-LEFT TRANSPORT CONTROLS — position never moves!
            ui.allocate_ui_with_layout(
                Vec2::new(340.0, 44.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    if view.is_demo_playing {
                        if ui.add(danger_button("Stop Demo")).clicked() {
                            action = StatusBarAction::StopDemo;
                        }
                        ui.add_space(6.0);
                        let demo_text = view
                            .demo_engine_label
                            .unwrap_or("Acoustic Grand Piano");
                        ui.add(
                            egui::Label::new(
                                RichText::new(demo_text)
                                    .color(theme::SUCCESS)
                                    .size(12.0),
                            )
                            .wrap_mode(TextWrapMode::Truncate),
                        );
                    } else if is_active {
                        if ui.add(danger_button("Stop")).clicked() {
                            action = StatusBarAction::StopSession;
                        }
                        if ui
                            .add_enabled(!view.completed, secondary_button("Skip"))
                            .clicked()
                        {
                            action = StatusBarAction::Skip;
                        }
                        if ui.add(secondary_button("Restart")).clicked() {
                            action = StatusBarAction::Restart;
                        }
                    } else {
                        let start_label = match view.mode {
                            AppMode::Practice => "Start Practice",
                            AppMode::Game => "Start Game",
                        };
                        if ui
                            .add_enabled(can_start, primary_button(start_label))
                            .clicked()
                        {
                            action = StatusBarAction::StartSession;
                        }
                        if view.mode == AppMode::Game {
                            if ui
                                .add_enabled(can_start, demo_button("Play Demo"))
                                .on_hover_text(
                                    "Hear the computer play the transcribed piano notes",
                                )
                                .clicked()
                            {
                                action = StatusBarAction::StartDemo;
                            }
                        }
                        if view.total_steps > 0 && (view.progress_steps > 0 || view.hits > 0) {
                            if ui.add(secondary_button("Restart")).clicked() {
                                action = StatusBarAction::Restart;
                            }
                        }
                    }
                },
            );

            ui.separator();

            // 2. FIXED-WIDTH TARGET / NOW PLAYING READOUT (truncated cleanly, zero reflow)
            ui.allocate_ui_with_layout(
                Vec2::new(190.0, 44.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.label(
                        RichText::new(if view.is_demo_playing {
                            "PLAYING"
                        } else {
                            "TARGET NOTE"
                        })
                        .color(theme::TEXT_MUTED)
                        .size(10.0)
                        .strong(),
                    );
                    let target_text =
                        if !view.is_demo_playing && view.completed && view.total_steps > 0 {
                            "Complete".to_string()
                        } else {
                            format_target_notes(view.target_pitches)
                        };
                    let target_color =
                        if view.is_demo_playing || (view.completed && view.total_steps > 0) {
                            theme::SUCCESS
                        } else {
                            theme::ACCENT
                        };
                    ui.add(
                        egui::Label::new(
                            RichText::new(target_text)
                                .font(FontId::new(20.0, FontFamily::Monospace))
                                .color(target_color)
                                .strong(),
                        )
                        .wrap_mode(TextWrapMode::Truncate),
                    );
                },
            );

            ui.separator();

            // 3. FIXED-WIDTH ANIMATED SCORE READOUT (pop animation stays inside fixed box)
            ui.allocate_ui_with_layout(
                Vec2::new(105.0, 44.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.label(
                        RichText::new(if view.is_demo_playing { "NOTES" } else { "SCORE" })
                            .color(theme::TEXT_MUTED)
                            .size(10.0)
                            .strong(),
                    );
                    let score_size = (20.0 * view.score_scale.clamp(1.0, 1.25)).min(25.0);
                    let score_color = if view.score_scale > 1.02 {
                        theme::SUCCESS
                    } else {
                        theme::TEXT
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{}/{}", view.hits, view.total_steps))
                                .font(FontId::new(score_size, FontFamily::Monospace))
                                .color(score_color)
                                .strong(),
                        )
                        .wrap_mode(TextWrapMode::Truncate),
                    );
                },
            );

            // 4. RIGHT-ALIGNED FEEDBACK, TOLERANCE & PROGRESS
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        if !view.is_demo_playing {
                            let mut tol = view.allow_semitone_tolerance;
                            if ui
                                .checkbox(&mut tol, "±1 semitone")
                                .on_hover_text(
                                    "Allow ±1 semitone pitch tolerance instead of exact MIDI match",
                                )
                                .changed()
                            {
                                action = StatusBarAction::ToggleSemitoneTolerance(tol);
                            }
                            ui.add_space(8.0);
                            if let Some(fb) = view.last_feedback {
                                let note_name = midi_to_note_name(fb.pitch);
                                let (tag, color) = match fb.outcome {
                                    FeedbackOutcome::Correct => ("✓", theme::SUCCESS),
                                    FeedbackOutcome::Wrong => ("×", theme::ERROR),
                                };
                                ui.label(
                                    RichText::new(format!("Mic: {note_name} {tag}"))
                                        .font(FontId::new(12.5, FontFamily::Monospace))
                                        .color(color)
                                        .strong(),
                                );
                            } else {
                                ui.label(
                                    RichText::new("Mic: —")
                                        .font(FontId::new(12.5, FontFamily::Monospace))
                                        .color(theme::TEXT_MUTED),
                                );
                            }
                        }
                    });

                    if view.total_steps > 0 {
                        ui.add_space(4.0);
                        let progress = (view.progress_steps as f32 / view.total_steps as f32)
                            .clamp(0.0, 1.0);
                        let bar_color = if view.is_demo_playing {
                            theme::SUCCESS
                        } else {
                            theme::ACCENT
                        };
                        ui.add(
                            ProgressBar::new(progress)
                                .fill(bar_color)
                                .desired_width(210.0)
                                .desired_height(13.0)
                                .rounding(Rounding::same(5.0))
                                .text(format!(
                                    "{} / {}",
                                    view.progress_steps.min(view.total_steps),
                                    view.total_steps
                                )),
                        );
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
    fn format_duration_mm_ss() {
        assert_eq!(format_duration(0.0), "00:00");
        assert_eq!(format_duration(5.2), "00:05");
        assert_eq!(format_duration(125.0), "02:05");
        assert_eq!(format_duration(-1.0), "00:00");
    }

    #[test]
    fn format_target_notes_single_and_chord() {
        assert_eq!(format_target_notes(&[]), "—");
        assert_eq!(format_target_notes(&[60]), "C4");
        assert_eq!(format_target_notes(&[60, 64, 67]), "C4 · E4 · G4");
        assert_eq!(format_target_notes(&[48, 60, 64, 67]), "C3 · C4 · … · G4");
    }
}
