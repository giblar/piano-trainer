//! Top toolbar and bottom practice status bar UI.

use egui::{Color32, ProgressBar, RichText, Ui};

use crate::types::{midi_to_note_name, AppState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopBarAction {
    None,
    LoadFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusBarAction {
    None,
    StartPractice,
    StopPractice,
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

/// Format a list of active target pitches (single note or chord).
pub fn format_target_notes(pitches: &[u8]) -> String {
    if pitches.is_empty() {
        return "-".to_string();
    }
    if pitches.len() == 1 {
        return midi_to_note_name(pitches[0]);
    }
    let names: Vec<String> = pitches.iter().map(|&p| midi_to_note_name(p)).collect();
    let highest = *pitches.iter().max().unwrap();
    format!("{} (play {})", names.join(" + "), midi_to_note_name(highest))
}

/// Draw top file-selection & transcription progress section.
pub fn draw_top_bar(
    ui: &mut Ui,
    state: &AppState,
    file_name: Option<&str>,
    duration_secs: Option<f32>,
    transcription_progress: f32,
    note_count: usize,
) -> TopBarAction {
    let mut action = TopBarAction::None;
    let busy = matches!(state, AppState::LoadingAudio | AppState::Transcribing);

    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy, egui::Button::new("Load Audio File"))
            .clicked()
        {
            action = TopBarAction::LoadFile;
        }

        ui.separator();

        match (file_name, duration_secs) {
            (Some(name), Some(dur)) => {
                ui.label(format!("File: {name} ({})", format_duration(dur)));
            }
            (Some(name), None) => {
                ui.label(format!("File: {name}"));
            }
            _ => {
                ui.label(
                    RichText::new("No file loaded (supports WAV, MP3, FLAC)")
                        .color(Color32::GRAY),
                );
            }
        }
    });

    ui.add_space(4.0);

    match state {
        AppState::Idle => {
            ui.label("Status: Idle — load a local audio file to begin.");
        }
        AppState::LoadingAudio => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Status: Decoding audio file...");
            });
        }
        AppState::Transcribing => {
            let pct = (transcription_progress.clamp(0.0, 1.0) * 100.0).round() as u32;
            ui.horizontal(|ui| {
                ui.label(format!("Status: Transcribing... {pct}%"));
                ui.add(
                    ProgressBar::new(transcription_progress.clamp(0.0, 1.0))
                        .desired_width(260.0)
                        .show_percentage(),
                );
            });
        }
        AppState::ReadyToPractice => {
            ui.label(
                RichText::new(format!(
                    "Status: Ready to practice ({note_count} transcribed notes)."
                ))
                .color(Color32::from_rgb(74, 222, 128)),
            );
        }
        AppState::Practicing => {
            ui.label(
                RichText::new("Status: Practicing — microphone active, listening...")
                    .color(Color32::from_rgb(96, 165, 250)),
            );
        }
        AppState::Error(msg) => {
            ui.label(
                RichText::new(format!("Error: {msg}")).color(Color32::from_rgb(248, 113, 113)),
            );
        }
    }

    action
}

/// Information passed to the bottom status bar.
pub struct StatusBarView<'a> {
    pub state: &'a AppState,
    pub target_pitches: &'a [u8],
    pub hits: usize,
    pub total_steps: usize,
    pub current_step: usize,
    pub completed: bool,
    pub last_feedback: Option<LastFeedback>,
    pub allow_semitone_tolerance: bool,
}

/// Draw bottom status bar (target note, score, progress, practice controls, last detected note).
pub fn draw_status_bar(ui: &mut Ui, view: &StatusBarView<'_>) -> StatusBarAction {
    let mut action = StatusBarAction::None;

    let can_practice = matches!(
        view.state,
        AppState::ReadyToPractice | AppState::Practicing | AppState::Error(_)
    ) && view.total_steps > 0;
    let is_practicing = matches!(view.state, AppState::Practicing);

    ui.horizontal(|ui| {
        let target_text = if view.completed && view.total_steps > 0 {
            "Done!".to_string()
        } else {
            format_target_notes(view.target_pitches)
        };
        ui.label(
            RichText::new(format!("Target: {target_text}"))
                .strong()
                .size(16.0),
        );

        ui.separator();

        ui.label(
            RichText::new(format!("Score: {}/{} correct", view.hits, view.total_steps))
                .strong()
                .size(16.0),
        );

        ui.separator();

        if is_practicing {
            if ui.button("Stop Practice").clicked() {
                action = StatusBarAction::StopPractice;
            }
            if ui
                .add_enabled(!view.completed, egui::Button::new("Skip"))
                .clicked()
            {
                action = StatusBarAction::Skip;
            }
            if ui.button("Restart").clicked() {
                action = StatusBarAction::Restart;
            }
        } else {
            if ui
                .add_enabled(can_practice, egui::Button::new("Start Practice"))
                .clicked()
            {
                action = StatusBarAction::StartPractice;
            }
            if view.total_steps > 0 && (view.current_step > 0 || view.hits > 0) {
                if ui.button("Restart").clicked() {
                    action = StatusBarAction::Restart;
                }
            }
        }

        ui.separator();
        let mut tol = view.allow_semitone_tolerance;
        if ui
            .checkbox(&mut tol, "±1 semitone")
            .on_hover_text("Allow ±1 semitone pitch tolerance instead of exact MIDI match")
            .changed()
        {
            action = StatusBarAction::ToggleSemitoneTolerance(tol);
        }
    });

    ui.add_space(4.0);

    ui.horizontal(|ui| {
        if let Some(fb) = view.last_feedback {
            let note_name = midi_to_note_name(fb.pitch);
            let (tag, color) = match fb.outcome {
                FeedbackOutcome::Correct => ("correct", Color32::from_rgb(74, 222, 128)),
                FeedbackOutcome::Wrong => ("wrong", Color32::from_rgb(248, 113, 113)),
            };
            ui.label("Last detected:");
            ui.label(
                RichText::new(format!("{note_name} ({tag})"))
                    .color(color)
                    .strong(),
            );
        } else {
            ui.label(RichText::new("Last detected: —").color(Color32::GRAY));
        }

        if view.total_steps > 0 {
            ui.separator();
            let progress = (view.current_step as f32 / view.total_steps as f32).clamp(0.0, 1.0);
            ui.add(
                ProgressBar::new(progress)
                    .desired_width(220.0)
                    .text(format!(
                        "Step {}/{}",
                        view.current_step.min(view.total_steps),
                        view.total_steps
                    )),
            );
        }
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
        assert_eq!(format_target_notes(&[]), "-");
        assert_eq!(format_target_notes(&[60]), "C4");
        assert_eq!(format_target_notes(&[60, 64, 67]), "C4 + E4 + G4 (play G4)");
    }
}
