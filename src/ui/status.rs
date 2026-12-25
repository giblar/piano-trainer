//! Polished dark-mode top bar (with Practice/Game mode toggle & Piano Isolation toggle)
//! and jitter-free bottom status bar with fixed-position transport controls.

use egui::{
    Align, Align2, Button, Color32, FontFamily, FontId, Layout, Pos2, ProgressBar, Rect, RichText,
    Rounding, Sense, Stroke, TextWrapMode, Ui, Vec2,
};

use crate::types::{midi_to_note_name, AppMode, AppState, NoteEvent};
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

/// Information passed to the scrubbable song timeline bar (garis + bulet) + output volume control.
pub struct TimelineView<'a> {
    pub current_ms: u64,
    pub total_ms: u64,
    pub is_demo_playing: bool,
    pub notes: &'a [NoteEvent],
    pub volume: f32,
    pub muted: bool,
}

/// User interactions returned from [`draw_timeline_bar`].
#[derive(Debug, Default, Clone, Copy)]
pub struct TimelineAction {
    pub seek_ms: Option<u64>,
    pub set_volume: Option<f32>,
    pub toggle_mute: bool,
}

/// Format milliseconds as `MM:SS`.
pub fn format_time_ms(ms: u64) -> String {
    format_duration(ms as f32 / 1000.0)
}

/// Draw a minimal vector speaker icon (clickable mute toggle) + sleek horizontal volume slider.
fn draw_volume_control(ui: &mut Ui, volume: f32, muted: bool) -> (Option<f32>, bool) {
    let mut set_volume = None;
    let mut toggle_mute = false;
    let effective = if muted { 0.0 } else { volume.clamp(0.0, 1.0) };

    // 1. Minimal vector speaker button (click to mute / unmute)
    let (icon_rect, icon_resp) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::click());
    if icon_resp.clicked() {
        toggle_mute = true;
    }
    let icon_color = if muted || effective <= 0.001 {
        theme::ERROR
    } else if icon_resp.hovered() {
        theme::ACCENT_HOVER
    } else {
        theme::TEXT
    };
    let p = ui.painter();
    if icon_resp.hovered() {
        p.rect_filled(icon_rect, Rounding::same(5.0), theme::SURFACE);
    }
    let cx = icon_rect.left() + 4.5;
    let cy = icon_rect.center().y;
    // Speaker body + cone
    p.rect_filled(
        Rect::from_min_max(Pos2::new(cx, cy - 2.5), Pos2::new(cx + 3.2, cy + 2.5)),
        Rounding::same(1.0),
        icon_color,
    );
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(cx + 2.8, cy - 2.5),
            Pos2::new(cx + 7.2, cy - 5.5),
            Pos2::new(cx + 7.2, cy + 5.5),
            Pos2::new(cx + 2.8, cy + 2.5),
        ],
        icon_color,
        Stroke::NONE,
    ));
    if muted || effective <= 0.001 {
        // Muted cross
        let x0 = cx + 9.5;
        p.line_segment(
            [Pos2::new(x0, cy - 3.0), Pos2::new(x0 + 5.0, cy + 3.0)],
            Stroke::new(1.5_f32, theme::ERROR),
        );
        p.line_segment(
            [Pos2::new(x0, cy + 3.0), Pos2::new(x0 + 5.0, cy - 3.0)],
            Stroke::new(1.5_f32, theme::ERROR),
        );
    } else {
        // Sound wave bars proportional to volume level
        let w_stroke = Stroke::new(1.4_f32, icon_color);
        p.line_segment(
            [Pos2::new(cx + 10.0, cy - 2.6), Pos2::new(cx + 10.0, cy + 2.6)],
            w_stroke,
        );
        if effective > 0.45 {
            p.line_segment(
                [Pos2::new(cx + 13.0, cy - 4.6), Pos2::new(cx + 13.0, cy + 4.6)],
                w_stroke,
            );
        }
    }
    icon_resp.on_hover_text(if muted { "Unmute audio" } else { "Mute audio" });

    // 2. Interactive volume slider (matching timeline rail + circular thumb)
    let (vol_rect, vol_resp) = ui.allocate_exact_size(Vec2::new(78.0, 22.0), Sense::click_and_drag());
    let pad = 5.0_f32;
    let left = vol_rect.left() + pad;
    let right = (vol_rect.right() - pad).max(left + 1.0);
    let width = right - left;
    let mid_y = vol_rect.center().y;
    let rail_h = 4.5_f32;

    let mut display_vol = effective;
    if let Some(pos) = vol_resp.interact_pointer_pos() {
        if vol_resp.dragged() || vol_resp.clicked() {
            let v = ((pos.x - left) / width).clamp(0.0, 1.0);
            display_vol = v;
            set_volume = Some(v);
        }
    }

    let vp = ui.painter();
    let rail = Rect::from_min_max(
        Pos2::new(left, mid_y - rail_h * 0.5),
        Pos2::new(right, mid_y + rail_h * 0.5),
    );
    vp.rect_filled(rail, Rounding::same(rail_h * 0.5), theme::SURFACE);

    let accent = if muted || display_vol <= 0.001 {
        theme::TEXT_MUTED
    } else {
        theme::SUCCESS
    };
    let knob_x = left + display_vol * width;
    vp.rect_filled(
        Rect::from_min_max(
            Pos2::new(left, mid_y - rail_h * 0.5),
            Pos2::new(knob_x.max(left), mid_y + rail_h * 0.5),
        ),
        Rounding::same(rail_h * 0.5),
        accent,
    );

    let active = vol_resp.hovered() || vol_resp.dragged();
    let knob_r = if active { 6.5_f32 } else { 5.2_f32 };
    let center = Pos2::new(knob_x, mid_y);
    if active {
        vp.circle_filled(
            center,
            knob_r + 3.5,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 60),
        );
    }
    vp.circle_filled(center, knob_r, accent);
    vp.circle_stroke(
        center,
        knob_r,
        Stroke::new(1.5_f32, Color32::from_rgb(0xf4, 0xf6, 0xff)),
    );
    vol_resp.on_hover_text("Audio output volume");

    // 3. Fixed-width monospace percentage readout
    let pct = (display_vol * 100.0).round() as u32;
    ui.allocate_ui_with_layout(
        Vec2::new(34.0, 22.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.label(
                RichText::new(format!("{pct}%"))
                    .font(FontId::new(11.0, FontFamily::Monospace))
                    .color(theme::TEXT_MUTED),
            );
        },
    );

    (set_volume, toggle_mute)
}

/// Draw a sleek interactive audio-player-style seek bar (horizontal track + draggable circular thumb)
/// with subtle note-activity ticks, hover timestamp readout, and output audio volume control.
pub fn draw_timeline_bar(ui: &mut Ui, view: &TimelineView<'_>) -> TimelineAction {
    if view.total_ms == 0 {
        return TimelineAction::default();
    }
    let mut action = TimelineAction::default();
    let total_f = view.total_ms.max(1) as f32;
    let progress = (view.current_ms as f32 / total_f).clamp(0.0, 1.0);
    let accent = if view.is_demo_playing {
        theme::SUCCESS
    } else {
        theme::ACCENT
    };

    egui::Frame::none()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .rounding(Rounding::same(theme::PANEL_ROUNDING))
        .inner_margin(egui::Margin::symmetric(14.0, 6.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                ui.label(
                    RichText::new(format_time_ms(view.current_ms.min(view.total_ms)))
                        .font(FontId::new(12.0, FontFamily::Monospace))
                        .color(theme::TEXT),
                );

                // Reserve space on the right for total duration + separator + volume control (~228px).
                let desired_w = (ui.available_width() - 228.0).max(140.0);
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(desired_w, 22.0), Sense::click_and_drag());

                let pad_x = 8.0_f32;
                let rail_left = rect.left() + pad_x;
                let rail_right = (rect.right() - pad_x).max(rail_left + 1.0);
                let rail_w = rail_right - rail_left;
                let center_y = rect.center().y;
                let rail_h = 5.0_f32;

                let mut display_frac = progress;
                let mut hover_frac: Option<f32> = None;
                if let Some(pos) = response.interact_pointer_pos() {
                    let frac = ((pos.x - rail_left) / rail_w).clamp(0.0, 1.0);
                    if response.dragged() || response.clicked() {
                        display_frac = frac;
                        action.seek_ms = Some((frac * total_f).round() as u64);
                    }
                }
                if response.hovered() || response.dragged() {
                    if let Some(pos) = ui.ctx().pointer_hover_pos() {
                        hover_frac = Some(((pos.x - rail_left) / rail_w).clamp(0.0, 1.0));
                    }
                }

                let painter = ui.painter();

                let rail_rect = Rect::from_min_max(
                    Pos2::new(rail_left, center_y - rail_h * 0.5),
                    Pos2::new(rail_right, center_y + rail_h * 0.5),
                );
                painter.rect_filled(rail_rect, Rounding::same(rail_h * 0.5), theme::SURFACE);

                let buckets = (rail_w / 4.0).floor().clamp(24.0, 180.0) as usize;
                let mut has_note = vec![false; buckets];
                for n in view.notes {
                    let b = ((n.start_time_ms as f32 / total_f) * buckets as f32) as usize;
                    if b < buckets {
                        has_note[b] = true;
                    }
                }
                let tick_color = Color32::from_rgba_unmultiplied(0xc0, 0xca, 0xf5, 36);
                for (b, &active) in has_note.iter().enumerate() {
                    if active {
                        let x = rail_left + ((b as f32 + 0.5) / buckets as f32) * rail_w;
                        painter.line_segment(
                            [
                                Pos2::new(x, center_y - rail_h * 0.5 - 2.0),
                                Pos2::new(x, center_y + rail_h * 0.5 + 2.0),
                            ],
                            Stroke::new(1.5_f32, tick_color),
                        );
                    }
                }

                let thumb_x = rail_left + display_frac * rail_w;
                let filled_rect = Rect::from_min_max(
                    Pos2::new(rail_left, center_y - rail_h * 0.5),
                    Pos2::new(thumb_x.max(rail_left), center_y + rail_h * 0.5),
                );
                painter.rect_filled(filled_rect, Rounding::same(rail_h * 0.5), accent);

                let active_thumb = response.hovered() || response.dragged();
                let thumb_center = Pos2::new(thumb_x, center_y);
                let thumb_r = if active_thumb { 8.0_f32 } else { 6.5_f32 };
                if active_thumb {
                    let glow = Color32::from_rgba_unmultiplied(
                        accent.r(),
                        accent.g(),
                        accent.b(),
                        65,
                    );
                    painter.circle_filled(thumb_center, thumb_r + 4.5, glow);
                }
                painter.circle_filled(thumb_center, thumb_r, accent);
                painter.circle_stroke(
                    thumb_center,
                    thumb_r,
                    Stroke::new(1.8_f32, Color32::from_rgb(0xf4, 0xf6, 0xff)),
                );

                if let Some(hf) = hover_frac {
                    let hover_ms = (hf * total_f).round() as u64;
                    let hx = rail_left + hf * rail_w;
                    let label = format_time_ms(hover_ms);
                    let badge_center = Pos2::new(
                        hx.clamp(rail_left + 22.0, rail_right - 22.0),
                        rect.top() - 7.0,
                    );
                    let badge_rect =
                        Rect::from_center_size(badge_center, Vec2::new(42.0, 16.0));
                    painter.rect_filled(badge_rect, Rounding::same(4.0), theme::SURFACE);
                    painter.rect_stroke(
                        badge_rect,
                        Rounding::same(4.0),
                        Stroke::new(1.0_f32, theme::BORDER),
                    );
                    painter.text(
                        badge_center,
                        Align2::CENTER_CENTER,
                        label,
                        FontId::new(10.5, FontFamily::Monospace),
                        theme::TEXT,
                    );
                }

                ui.label(
                    RichText::new(format_time_ms(view.total_ms))
                        .font(FontId::new(12.0, FontFamily::Monospace))
                        .color(theme::TEXT_MUTED),
                );

                ui.separator();

                let (vol, mute) = draw_volume_control(ui, view.volume, view.muted);
                action.set_volume = vol;
                action.toggle_mute = mute;
            });
        });

    action
}

/// Draw a compact real-time microphone input level meter (`0.0..=1.0`, green -> amber -> red)
/// with a subtle trigger-threshold tick so the user can see live mic signal strength.
fn draw_mic_level_meter(ui: &mut Ui, level: f32, active: bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(66.0, 10.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(4.0), theme::SURFACE);
    p.rect_stroke(rect, Rounding::same(4.0), Stroke::new(1.0_f32, theme::BORDER));

    let lvl = if active { level.clamp(0.0, 1.0) } else { 0.0 };
    if lvl > 0.01 {
        let inner = rect.shrink(1.5);
        let fill_w = inner.width() * lvl;
        let fill_color = if lvl >= 0.85 {
            theme::ERROR
        } else if lvl >= 0.62 {
            theme::MISSED
        } else {
            theme::SUCCESS
        };
        let fill_rect = Rect::from_min_size(inner.min, Vec2::new(fill_w.max(3.0), inner.height()));
        p.rect_filled(fill_rect, Rounding::same(2.5), fill_color);
    }

    // Subtle vertical reference mark at default pitch-detection RMS threshold (~0.32 on -54..0 dB scale).
    let thresh_x = rect.left() + rect.width() * 0.32;
    p.line_segment(
        [
            Pos2::new(thresh_x, rect.top() + 1.0),
            Pos2::new(thresh_x, rect.bottom() - 1.0),
        ],
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(0xc0, 0xca, 0xf5, 90),
        ),
    );

    resp.on_hover_text(if active {
        format!("Mic input level: {:.0}%", lvl * 100.0)
    } else {
        "Mic input level (active while listening)".to_string()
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
    pub mic_input_level: f32,
    pub mic_active: bool,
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
                            ui.add_space(6.0);
                            draw_mic_level_meter(ui, view.mic_input_level, view.mic_active);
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
