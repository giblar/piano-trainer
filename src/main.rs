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
            .with_inner_size([1180.0, 620.0])
            .with_min_inner_size([860.0, 460.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Piano Trainer",
        options,
        Box::new(|cc| Ok(Box::new(PianoTrainerApp::new(cc)))),
    )
}
