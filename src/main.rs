mod app;
mod audio;
mod engine;
mod pitch;
mod transcription;
mod types;
mod ui;

use app::PianoTrainerApp;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 440.0])
            .with_min_inner_size([800.0, 340.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Local Piano Trainer",
        options,
        Box::new(|cc| Ok(Box::new(PianoTrainerApp::new(cc)))),
    )
}
