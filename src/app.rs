use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::audio::loader::{self, SUPPORTED_EXTENSIONS};
use crate::transcription::basic_pitch::{self, TranscriptionEvent};
use crate::types::{AppState, AudioData, NoteEvent};
use crate::ui::piano::{draw_piano, PianoHighlights};
use crate::ui::status::{
    draw_status_bar, draw_top_bar, LastFeedback, StatusBarAction, StatusBarView, TopBarAction,
};

enum LoadEvent {
    Loaded(AudioData),
    Failed(String),
}

pub struct PianoTrainerApp {
    pub state: AppState,
    file_name: Option<String>,
    duration_secs: Option<f32>,
    transcription_progress: f32,
    transcribed_notes: Vec<NoteEvent>,
    current_note_index: usize,
    hits: usize,
    last_feedback: Option<LastFeedback>,
    highlights: PianoHighlights,
    load_rx: Option<mpsc::Receiver<LoadEvent>>,
    transcription_rx: Option<mpsc::Receiver<TranscriptionEvent>>,
}

impl Default for PianoTrainerApp {
    fn default() -> Self {
        Self {
            state: AppState::Idle,
            file_name: None,
            duration_secs: None,
            transcription_progress: 0.0,
            transcribed_notes: Vec::new(),
            current_note_index: 0,
            hits: 0,
            last_feedback: None,
            highlights: PianoHighlights::default(),
            load_rx: None,
            transcription_rx: None,
        }
    }
}

impl PianoTrainerApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self::default()
    }

    fn open_audio_file(&mut self, ctx: &egui::Context) {
        let picked = rfd::FileDialog::new()
            .add_filter("Audio files (WAV, MP3, FLAC)", SUPPORTED_EXTENSIONS)
            .pick_file();

        if let Some(path) = picked {
            self.start_loading_file(path, ctx);
        }
    }

    fn start_loading_file(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        self.duration_secs = None;
        self.transcription_progress = 0.0;
        self.transcribed_notes.clear();
        self.current_note_index = 0;
        self.hits = 0;
        self.last_feedback = None;
        self.highlights.clear();
        self.transcription_rx = None;
        self.state = AppState::LoadingAudio;

        let (tx, rx) = mpsc::channel();
        let wake_ctx = ctx.clone();
        thread::Builder::new()
            .name("audio-loader".to_string())
            .spawn(move || {
                let ev = match loader::load_audio(&path) {
                    Ok(audio) => LoadEvent::Loaded(audio),
                    Err(err) => LoadEvent::Failed(err.to_string()),
                };
                let _ = tx.send(ev);
                wake_ctx.request_repaint();
            })
            .expect("failed to spawn audio loader thread");

        self.load_rx = Some(rx);
    }

    fn poll_background_tasks(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.load_rx.take() {
            match rx.try_recv() {
                Ok(LoadEvent::Loaded(audio)) => {
                    self.duration_secs = Some(audio.duration_secs);
                    self.transcription_progress = 0.0;
                    self.state = AppState::Transcribing;
                    let wake_ctx = ctx.clone();
                    let wake: Arc<dyn Fn() + Send + Sync> =
                        Arc::new(move || wake_ctx.request_repaint());
                    self.transcription_rx =
                        Some(basic_pitch::spawn_transcription(audio, Some(wake)));
                }
                Ok(LoadEvent::Failed(err)) => {
                    self.state = AppState::Error(err);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.load_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.state = AppState::Error("Audio loader thread exited unexpectedly".into());
                }
            }
        }

        if let Some(rx) = self.transcription_rx.take() {
            let mut keep_rx = true;
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    TranscriptionEvent::Progress(p) => {
                        self.transcription_progress = p;
                    }
                    TranscriptionEvent::Finished(notes) => {
                        self.transcription_progress = 1.0;
                        self.transcribed_notes = notes;
                        self.current_note_index = 0;
                        self.hits = 0;
                        self.last_feedback = None;
                        self.sync_target_highlight();
                        self.state = if self.transcribed_notes.is_empty() {
                            AppState::Error(
                                "No piano notes were detected in this audio file.".into(),
                            )
                        } else {
                            AppState::ReadyToPractice
                        };
                        keep_rx = false;
                        break;
                    }
                    TranscriptionEvent::Failed(err) => {
                        self.state = AppState::Error(err);
                        keep_rx = false;
                        break;
                    }
                }
            }
            if keep_rx {
                self.transcription_rx = Some(rx);
            }
        }
    }

    fn sync_target_highlight(&mut self) {
        if let Some(note) = self.transcribed_notes.get(self.current_note_index) {
            self.highlights.set_targets(vec![note.pitch]);
        } else {
            self.highlights.set_targets(Vec::new());
        }
    }
}

impl eframe::App for PianoTrainerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background_tasks(ctx);

        let now = Instant::now();
        self.highlights.prune_expired(now);
        if self.highlights.has_active_flashes(now) {
            ctx.request_repaint_after(Duration::from_millis(30));
        }

        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            let action = draw_top_bar(
                ui,
                &self.state,
                self.file_name.as_deref(),
                self.duration_secs,
                self.transcription_progress,
                self.transcribed_notes.len(),
            );
            ui.add_space(6.0);

            if action == TopBarAction::LoadFile {
                self.open_audio_file(ctx);
            }
        });

        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            let completed = !self.transcribed_notes.is_empty()
                && self.current_note_index >= self.transcribed_notes.len();
            let view = StatusBarView {
                state: &self.state,
                target_pitches: &self.highlights.target_pitches,
                hits: self.hits,
                total_steps: self.transcribed_notes.len(),
                current_step: self.current_note_index,
                completed,
                last_feedback: self.last_feedback,
            };
            let action = draw_status_bar(ui, &view);
            ui.add_space(6.0);

            match action {
                StatusBarAction::StartPractice => {
                    self.state = AppState::Practicing;
                    self.sync_target_highlight();
                }
                StatusBarAction::StopPractice => {
                    self.state = AppState::ReadyToPractice;
                }
                StatusBarAction::Skip => {
                    if self.current_note_index < self.transcribed_notes.len() {
                        self.current_note_index += 1;
                        self.sync_target_highlight();
                    }
                }
                StatusBarAction::Restart => {
                    self.current_note_index = 0;
                    self.hits = 0;
                    self.last_feedback = None;
                    self.sync_target_highlight();
                }
                StatusBarAction::None => {}
            }
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(8.0);
                draw_piano(ui, &self.highlights, now);
            });
        });
    }
}
