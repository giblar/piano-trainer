use eframe::egui;

use crate::types::AppState;

pub struct PianoTrainerApp {
    pub state: AppState,
}

impl Default for PianoTrainerApp {
    fn default() -> Self {
        Self {
            state: AppState::Idle,
        }
    }
}

impl PianoTrainerApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self::default()
    }
}

impl eframe::App for PianoTrainerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Local Piano Trainer");
            ui.label(format!("State: {:?}", self.state));
        });
    }
}
