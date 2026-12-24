use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use eframe::egui;

use crate::audio::loader::{self, SUPPORTED_EXTENSIONS};
use crate::audio::mic::{MicEvent, MicSession};
use crate::engine::comparator::{ComparatorConfig, ComparisonOutcome, NoteComparator};
use crate::pitch::detector::PitchDetectorConfig;
use crate::transcription::basic_pitch::{self, TranscriptionEvent};
use crate::types::{AppState, AudioData, NoteEvent};
use crate::ui::anim::PianoAnimState;
use crate::ui::piano::draw_piano;
use crate::ui::status::{
    draw_status_bar, draw_top_bar, FeedbackOutcome, LastFeedback, StatusBarAction, StatusBarView,
    TopBarAction,
};
use crate::ui::theme;

enum LoadEvent {
    Loaded(AudioData),
    Failed(String),
}

pub struct PianoTrainerApp {
    pub state: AppState,
    file_name: Option<String>,
    duration_secs: Option<f32>,
    transcription_progress: f32,
    raw_notes: Vec<NoteEvent>,
    comparator: Option<NoteComparator>,
    allow_semitone_tolerance: bool,
    last_feedback: Option<LastFeedback>,
    piano_anim: PianoAnimState,
    load_rx: Option<mpsc::Receiver<LoadEvent>>,
    transcription_rx: Option<mpsc::Receiver<TranscriptionEvent>>,
    mic_session: Option<MicSession>,
    mic_rx: Option<mpsc::Receiver<MicEvent>>,
}

impl Default for PianoTrainerApp {
    fn default() -> Self {
        Self {
            state: AppState::Idle,
            file_name: None,
            duration_secs: None,
            transcription_progress: 0.0,
            raw_notes: Vec::new(),
            comparator: None,
            allow_semitone_tolerance: false,
            last_feedback: None,
            piano_anim: PianoAnimState::default(),
            load_rx: None,
            transcription_rx: None,
            mic_session: None,
            mic_rx: None,
        }
    }
}

impl PianoTrainerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_theme(&cc.egui_ctx);
        Self::default()
    }

    fn comparator_config(&self) -> ComparatorConfig {
        ComparatorConfig {
            pitch_tolerance_semitones: if self.allow_semitone_tolerance { 1 } else { 0 },
            ..Default::default()
        }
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
        self.stop_microphone();
        self.file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        self.duration_secs = None;
        self.transcription_progress = 0.0;
        self.raw_notes.clear();
        self.comparator = None;
        self.last_feedback = None;
        self.piano_anim.clear();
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

    fn start_practice(&mut self, ctx: &egui::Context, now_s: f64) {
        if let Some(cmp) = &mut self.comparator {
            if cmp.is_completed() {
                cmp.reset();
                self.last_feedback = None;
            }
        } else {
            return;
        }

        self.stop_microphone();
        let wake_ctx = ctx.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake_ctx.request_repaint());

        match MicSession::start(PitchDetectorConfig::default(), Some(wake)) {
            Ok((session, rx)) => {
                self.mic_session = Some(session);
                self.mic_rx = Some(rx);
                self.state = AppState::Practicing;
                self.sync_target_highlight(now_s);
            }
            Err(err) => {
                self.state = AppState::Error(err.to_string());
            }
        }
    }

    fn stop_microphone(&mut self) {
        self.mic_session.take();
        self.mic_rx.take();
    }

    fn stop_practice(&mut self) {
        self.stop_microphone();
        if self.comparator.is_some() {
            self.state = AppState::ReadyToPractice;
        } else {
            self.state = AppState::Idle;
        }
    }

    fn restart_practice(&mut self, now_s: f64) {
        if let Some(cmp) = &mut self.comparator {
            cmp.reset();
        }
        self.last_feedback = None;
        self.piano_anim.clear();
        self.sync_target_highlight(now_s);
    }

    fn skip_current_step(&mut self, now_s: f64) {
        let missed_pitches = self
            .comparator
            .as_ref()
            .map(NoteComparator::current_target_pitches)
            .unwrap_or_default();

        let completed = if let Some(cmp) = &mut self.comparator {
            cmp.skip();
            cmp.is_completed()
        } else {
            false
        };

        if !missed_pitches.is_empty() {
            self.piano_anim.trigger_missed(&missed_pitches, now_s);
        }
        self.sync_target_highlight(now_s);
        if completed && matches!(self.state, AppState::Practicing) {
            self.stop_practice();
        }
    }

    fn set_semitone_tolerance(&mut self, enabled: bool, now_s: f64) {
        self.allow_semitone_tolerance = enabled;
        if !self.raw_notes.is_empty() {
            let was_practicing = matches!(self.state, AppState::Practicing);
            self.comparator = Some(NoteComparator::new(
                self.raw_notes.clone(),
                self.comparator_config(),
            ));
            self.last_feedback = None;
            self.piano_anim.clear();
            self.sync_target_highlight(now_s);
            if !was_practicing && matches!(self.state, AppState::ReadyToPractice) {
                self.state = AppState::ReadyToPractice;
            }
        }
    }

    fn poll_background_tasks(&mut self, ctx: &egui::Context, now_s: f64) {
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
                        self.raw_notes = notes;
                        self.last_feedback = None;
                        self.piano_anim.clear();

                        if self.raw_notes.is_empty() {
                            self.comparator = None;
                            self.state = AppState::Error(
                                "No piano notes were detected in this audio file.".into(),
                            );
                        } else {
                            self.comparator = Some(NoteComparator::new(
                                self.raw_notes.clone(),
                                self.comparator_config(),
                            ));
                            self.sync_target_highlight(now_s);
                            self.state = AppState::ReadyToPractice;
                        }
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

        if let Some(rx) = self.mic_rx.take() {
            let mut keep_mic = true;
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    MicEvent::Note(detected) => {
                        self.piano_anim.trigger_pressed(detected.pitch, now_s);

                        let outcome = self
                            .comparator
                            .as_mut()
                            .map(|cmp| cmp.process_detected(&detected))
                            .unwrap_or(ComparisonOutcome::Ignored);

                        match outcome {
                            ComparisonOutcome::Hit { detected_pitch, .. } => {
                                self.piano_anim.trigger_hit(detected_pitch, now_s);
                                self.last_feedback = Some(LastFeedback {
                                    pitch: detected_pitch,
                                    outcome: FeedbackOutcome::Correct,
                                });
                                self.sync_target_highlight(now_s);
                                if self
                                    .comparator
                                    .as_ref()
                                    .map(NoteComparator::is_completed)
                                    .unwrap_or(false)
                                {
                                    keep_mic = false;
                                    self.state = AppState::ReadyToPractice;
                                    break;
                                }
                            }
                            ComparisonOutcome::WrongPitch { detected_pitch, .. } => {
                                self.piano_anim.trigger_wrong(detected_pitch, now_s);
                                self.last_feedback = Some(LastFeedback {
                                    pitch: detected_pitch,
                                    outcome: FeedbackOutcome::Wrong,
                                });
                            }
                            ComparisonOutcome::Ignored => {}
                        }
                    }
                    MicEvent::Error(err) => {
                        self.state = AppState::Error(err);
                        keep_mic = false;
                        break;
                    }
                }
            }

            if keep_mic {
                self.mic_rx = Some(rx);
            } else {
                self.mic_session.take();
            }
        }
    }

    fn sync_target_highlight(&mut self, now_s: f64) {
        let targets = self
            .comparator
            .as_ref()
            .map(NoteComparator::current_target_pitches)
            .unwrap_or_default();
        self.piano_anim.sync_targets(targets, now_s);
    }
}

impl eframe::App for PianoTrainerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now_s = ctx.input(|i| i.time);
        self.poll_background_tasks(ctx, now_s);

        self.piano_anim.prune(now_s);
        if self.piano_anim.has_active_animations(now_s) {
            ctx.request_repaint();
        } else if matches!(self.state, AppState::Practicing) {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        let outer_margin = egui::Frame::none()
            .fill(theme::BG)
            .inner_margin(egui::Margin::symmetric(14.0, 10.0));

        egui::TopBottomPanel::top("top_bar")
            .frame(outer_margin)
            .show_separator_line(false)
            .show(ctx, |ui| {
                let action = draw_top_bar(
                    ui,
                    &self.state,
                    self.file_name.as_deref(),
                    self.duration_secs,
                    self.transcription_progress,
                    self.raw_notes.len(),
                );

                if action == TopBarAction::LoadFile {
                    self.open_audio_file(ctx);
                }
            });

        egui::TopBottomPanel::bottom("status_bar")
            .frame(outer_margin)
            .show_separator_line(false)
            .show(ctx, |ui| {
                let (hits, total_steps, current_step, completed) = match &self.comparator {
                    Some(cmp) => (
                        cmp.hits(),
                        cmp.total_steps(),
                        cmp.current_step_index(),
                        cmp.is_completed(),
                    ),
                    None => (0, 0, 0, false),
                };

                let view = StatusBarView {
                    state: &self.state,
                    target_pitches: &self.piano_anim.target_pitches,
                    hits,
                    total_steps,
                    current_step,
                    completed,
                    last_feedback: self.last_feedback,
                    allow_semitone_tolerance: self.allow_semitone_tolerance,
                    score_scale: self.piano_anim.score_scale(now_s),
                };
                let action = draw_status_bar(ui, &view);

                match action {
                    StatusBarAction::StartPractice => self.start_practice(ctx, now_s),
                    StatusBarAction::StopPractice => self.stop_practice(),
                    StatusBarAction::Skip => self.skip_current_step(now_s),
                    StatusBarAction::Restart => self.restart_practice(now_s),
                    StatusBarAction::ToggleSemitoneTolerance(tol) => {
                        self.set_semitone_tolerance(tol, now_s);
                    }
                    StatusBarAction::None => {}
                }
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::BG)
                    .inner_margin(egui::Margin::symmetric(14.0, 6.0)),
            )
            .show(ctx, |ui| {
                let avail_h = ui.available_height();
                let piano_h = (avail_h * 0.72).clamp(160.0, 290.0);
                let top_pad = ((avail_h - piano_h) * 0.5).max(16.0);
                ui.vertical_centered(|ui| {
                    ui.add_space(top_pad);
                    draw_piano(ui, &self.piano_anim, now_s, piano_h);
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::detector::RealtimePitchDetector;
    use std::f32::consts::TAU;
    use std::fs::File;
    use std::io::Write;
    use std::process::Command;

    fn midi_to_hz(midi: u8) -> f32 {
        440.0 * 2.0_f32.powf((midi as f32 - 69.0) / 12.0)
    }

    fn build_pcm16_wav(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
        let data_size = (samples.len() * 2) as u32;
        let riff_size = 36 + data_size;
        let mut bytes = Vec::with_capacity((44 + data_size) as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&riff_size.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        for &s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn end_to_end_load_transcribe_and_practice_flow() {
        let sr = 44_100u32;
        let melody = [60u8, 64, 67];
        let note_samples = (sr as f32 * 0.7) as usize;
        let gap_samples = (sr as f32 * 0.2) as usize;
        let mut pcm = Vec::new();

        for &midi in &melody {
            let freq = midi_to_hz(midi);
            for i in 0..note_samples {
                let t = i as f32 / sr as f32;
                let env = (t * 25.0).min(1.0) * ((0.7 - t) * 25.0).clamp(0.0, 1.0);
                let s = env * (0.45 * (TAU * freq * t).sin() + 0.15 * (TAU * 2.0 * freq * t).sin());
                pcm.push((s * i16::MAX as f32) as i16);
            }
            pcm.extend(std::iter::repeat_n(0i16, gap_samples));
        }

        let wav_path = std::env::temp_dir().join(format!(
            "piano_trainer_e2e_{}.wav",
            std::process::id()
        ));
        let flac_path = std::env::temp_dir().join(format!(
            "piano_trainer_e2e_{}.flac",
            std::process::id()
        ));
        File::create(&wav_path)
            .unwrap()
            .write_all(&build_pcm16_wav(sr, &pcm))
            .unwrap();

        let load_path = if Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-i",
                wav_path.to_str().unwrap(),
                flac_path.to_str().unwrap(),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            &flac_path
        } else {
            &wav_path
        };

        let audio = loader::load_audio(load_path).expect("load audio should succeed");
        let _ = std::fs::remove_file(&wav_path);
        let _ = std::fs::remove_file(&flac_path);

        let notes = basic_pitch::transcribe_audio_with_progress(&audio, |_| {})
            .expect("transcription should succeed");
        assert!(
            notes.len() >= 3,
            "expected at least 3 transcribed notes, got: {notes:?}"
        );

        let mut comparator = NoteComparator::new(notes, ComparatorConfig::default());
        let det_cfg = PitchDetectorConfig::default();
        let mut detector = RealtimePitchDetector::new(det_cfg.clone());

        let total = comparator.total_steps();
        let mut time_ms = 0u64;

        let first_target = comparator.current_step().unwrap().required_pitch().unwrap();
        let wrong_pitch = if first_target < 108 {
            first_target + 1
        } else {
            first_target - 1
        };
        let wrong_wave: Vec<f32> = (0..det_cfg.window_size)
            .map(|i| {
                0.4 * (TAU * midi_to_hz(wrong_pitch) * i as f32 / det_cfg.sample_rate as f32).sin()
            })
            .collect();
        let wrong_detected = detector.detect_window(&wrong_wave, time_ms).unwrap();
        assert!(matches!(
            comparator.process_detected(&wrong_detected),
            ComparisonOutcome::WrongPitch { .. }
        ));
        time_ms += 400;

        while let Some(step) = comparator.current_step() {
            let target = step.required_pitch().unwrap();
            let wave: Vec<f32> = (0..det_cfg.window_size)
                .map(|i| {
                    0.4 * (TAU * midi_to_hz(target) * i as f32 / det_cfg.sample_rate as f32).sin()
                })
                .collect();
            let detected = detector
                .detect_window(&wave, time_ms)
                .expect("detector should recognize synthesized piano pitch");
            assert_eq!(detected.pitch, target);
            assert!(matches!(
                comparator.process_detected(&detected),
                ComparisonOutcome::Hit { .. }
            ));
            time_ms += 400;
        }

        assert!(comparator.is_completed());
        assert_eq!(comparator.hits(), total);
    }
}
