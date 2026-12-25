//! Real sampled acoustic grand piano playback engine for Demo / Auto-Play mode.
//!
//! Uses `rustysynth` (pure-Rust SoundFont 2 synthesizer) loaded with a real sampled
//! acoustic grand piano SoundFont (FreePats Yamaha Disklavier Pro `YDP-GrandPiano.sf2`,
//! or an installed OS SoundFont such as FluidR3/TimGM6mb), with stereo output,
//! sustain pedal (MIDI CC 64), and concert reverb. Falls back gracefully to a built-in
//! pure-Rust harmonic synthesizer if no `.sf2` is available offline.

use std::f32::consts::TAU;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result};
use directories::ProjectDirs;
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::transcription::piano_onnx::PedalEvent;
use crate::types::NoteEvent;

/// Extra silence tail after the final note ends so piano strings & reverb finish ringing cleanly.
const RELEASE_TAIL_MS: i64 = 1200;
/// Short lead-in before the first note sounds so opening blocks scroll visibly into the hit line.
pub const DEMO_LEAD_IN_MS: i64 = 1400;

/// FreePats Yamaha Disklavier Pro Acoustic Grand Piano SF2 archive (CC-BY 3.0, ~36 MB compressed).
pub const YDP_GRAND_PIANO_URL: &str =
    "https://freepats.zenvoid.org/Piano/YDP-GrandPiano/YDP-GrandPiano-SF2-20160804.tar.bz2";
const YDP_SF2_FILENAME: &str = "YDP-GrandPiano.sf2";
const MIN_VALID_SF2_BYTES: u64 = 1024 * 1024;

/// Cached loaded SoundFont so starting Demo Auto-Play is instant after first load.
static LOADED_SOUNDFONT: OnceLock<Mutex<Option<(String, Arc<SoundFont>)>>> = OnceLock::new();

/// Return the cache directory for piano SoundFonts (e.g. `~/.cache/piano-trainer/soundfonts`).
pub fn soundfont_cache_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("com", "piano-trainer", "piano-trainer") {
        dirs.cache_dir().join("soundfonts")
    } else {
        std::env::temp_dir()
            .join("piano-trainer")
            .join("soundfonts")
    }
}

/// Expected local cache path for the Yamaha Disklavier Pro Acoustic Grand Piano SF2.
pub fn cached_grand_piano_sf2_path() -> PathBuf {
    soundfont_cache_dir().join(YDP_SF2_FILENAME)
}

/// Ordered candidate SoundFont paths (preferring dedicated sampled concert grand pianos).
fn candidate_soundfont_paths() -> Vec<(String, PathBuf)> {
    let mut candidates = vec![(
        "Yamaha Grand Piano (SF2)".to_string(),
        cached_grand_piano_sf2_path(),
    )];

    // Allow user override via environment variable.
    if let Ok(custom) = std::env::var("PIANO_TRAINER_SF2") {
        let p = PathBuf::from(custom);
        let label = p
            .file_stem()
            .map(|s| format!("{} (SF2)", s.to_string_lossy()))
            .unwrap_or_else(|| "Custom Piano (SF2)".to_string());
        candidates.insert(0, (label, p));
    }

    let system_paths = [
        (
            "FluidR3 Grand Piano (SF2)",
            "/usr/share/sounds/sf2/FluidR3_GM.sf2",
        ),
        (
            "FluidR3 Grand Piano (SF2)",
            "/usr/share/soundfonts/FluidR3_GM.sf2",
        ),
        (
            "GeneralUser Grand Piano (SF2)",
            "/usr/share/sounds/sf2/GeneralUser_GS.sf2",
        ),
        (
            "System Grand Piano (SF2)",
            "/usr/share/sounds/sf2/default-GM.sf2",
        ),
        (
            "System Grand Piano (SF2)",
            "/usr/share/soundfonts/default.sf2",
        ),
        (
            "TimGM Grand Piano (SF2)",
            "/usr/share/sounds/sf2/TimGM6mb.sf2",
        ),
    ];
    for (label, path) in system_paths {
        candidates.push((label.to_string(), PathBuf::from(path)));
    }

    candidates
}

/// Download & extract the FreePats Yamaha Disklavier Pro Grand Piano SF2 into the cache if missing.
pub fn ensure_grand_piano_soundfont() -> Result<PathBuf> {
    let dest = cached_grand_piano_sf2_path();
    if fs::metadata(&dest)
        .map(|m| m.is_file() && m.len() >= MIN_VALID_SF2_BYTES)
        .unwrap_or(false)
    {
        return Ok(dest);
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).context("failed to create soundfont cache directory")?;
    }

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .context("failed to build HTTP client for SoundFont download")?;
    let resp = client
        .get(YDP_GRAND_PIANO_URL)
        .send()
        .context("failed to download Yamaha Grand Piano SoundFont")?
        .error_for_status()
        .context("HTTP error downloading Yamaha Grand Piano SoundFont")?;

    let bz_reader = bzip2_rs::DecoderReader::new(resp);
    let mut archive = tar::Archive::new(bz_reader);

    let part_path = dest.with_extension("sf2.part");
    let mut extracted = false;

    for entry in archive
        .entries()
        .context("failed to read Yamaha Grand Piano tar archive")?
    {
        let mut entry = entry.context("corrupt tar entry in SoundFont archive")?;
        let is_sf2 = entry
            .path()
            .ok()
            .and_then(|p| p.extension().map(|e| e.eq_ignore_ascii_case("sf2")))
            .unwrap_or(false);
        if is_sf2 {
            let mut out =
                File::create(&part_path).context("failed to create temporary SoundFont file")?;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = entry
                    .read(&mut buf)
                    .context("error decompressing Yamaha Grand Piano SF2")?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])
                    .context("error writing Yamaha Grand Piano SF2")?;
            }
            out.flush()?;
            extracted = true;
            break;
        }
    }

    if !extracted {
        let _ = fs::remove_file(&part_path);
        anyhow::bail!("no .sf2 file found inside Yamaha Grand Piano archive");
    }

    fs::rename(&part_path, &dest).context("failed to finalize cached SoundFont")?;

    // Clear in-memory SoundFont cache so next playback picks up the Yamaha Grand Piano.
    if let Some(cell) = LOADED_SOUNDFONT.get() {
        if let Ok(mut guard) = cell.lock() {
            *guard = None;
        }
    }
    Ok(dest)
}

/// Load the best available piano SoundFont from disk (cached in memory after first load).
pub fn load_best_piano_soundfont() -> Option<(String, Arc<SoundFont>)> {
    let cell = LOADED_SOUNDFONT.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cell.lock() {
        if let Some(cached) = guard.as_ref() {
            return Some(cached.clone());
        }
    }

    for (label, path) in candidate_soundfont_paths() {
        if !path.is_file() {
            continue;
        }
        if let Ok(sf) = load_soundfont_from_path(&path) {
            let entry = (label, sf);
            if let Ok(mut guard) = cell.lock() {
                *guard = Some(entry.clone());
            }
            return Some(entry);
        }
    }

    None
}

/// Load a specific `.sf2` SoundFont file from disk.
pub fn load_soundfont_from_path(path: &Path) -> Result<Arc<SoundFont>> {
    let file = File::open(path).with_context(|| format!("failed to open SF2: {}", path.display()))?;
    let mut reader = BufReader::new(file);
    let sf = SoundFont::new(&mut reader)
        .map_err(|e| anyhow::anyhow!("invalid SoundFont '{}': {e}", path.display()))?;
    Ok(Arc::new(sf))
}

/// Compute the initial song timestamp (ms) so the first note arrives shortly after start
/// rather than forcing the user through a long empty intro.
pub fn initial_song_time_ms(notes: &[NoteEvent], lead_in_ms: i64) -> i64 {
    let first_start = notes
        .iter()
        .map(|n| n.start_time_ms as i64)
        .min()
        .unwrap_or(0);
    first_start - lead_in_ms
}

/// Convert MIDI note number (21–108) to fundamental frequency in Hz.
pub fn midi_to_hz(midi: u8) -> f32 {
    440.0 * 2.0_f32.powf((midi as f32 - 69.0) / 12.0)
}

/// Map normalized `[0.0, 1.0]` note velocity to expressive acoustic MIDI velocity (`18..=124`).
fn to_midi_velocity(velocity: f32) -> i32 {
    let v = if velocity.is_finite() {
        velocity.clamp(0.05, 1.0)
    } else {
        0.6
    };
    let shaped = v.powf(0.72);
    (18.0 + shaped * 106.0).round().clamp(18.0, 124.0) as i32
}

/// Soft transparent limiter: linear below 0.85, gentle saturation only on extreme chord peaks.
#[inline]
fn soft_limit(x: f32) -> f32 {
    let ax = x.abs();
    if ax <= 0.85 {
        x
    } else {
        x.signum() * (0.85 + 0.15 * ((ax - 0.85) / 0.15).tanh())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MidiScheduleKind {
    PedalOff,
    NoteOff { pitch: u8 },
    PedalOn,
    NoteOn { pitch: u8, velocity: u8 },
}

impl MidiScheduleKind {
    fn sort_rank(self) -> u8 {
        match self {
            MidiScheduleKind::PedalOff => 0,
            MidiScheduleKind::NoteOff { .. } => 1,
            MidiScheduleKind::PedalOn => 2,
            MidiScheduleKind::NoteOn { .. } => 3,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ScheduledMidiEvent {
    sample_pos: i64,
    kind: MidiScheduleKind,
}

fn build_midi_schedule(
    notes: &[NoteEvent],
    pedals: &[PedalEvent],
    sample_rate: u32,
) -> (Vec<ScheduledMidiEvent>, i64) {
    let sr = sample_rate.max(8_000) as i64;
    let ms_to_sample = |ms: i64| (ms * sr) / 1000;

    // Pre-clamp overlapping same-pitch notes so an earlier note's NoteOff can never
    // prematurely cut off a freshly struck NoteOn of the same pitch.
    let mut sorted_notes: Vec<NoteEvent> = notes.to_vec();
    sorted_notes.sort_by_key(|n| (n.start_time_ms, n.pitch));

    let mut events = Vec::with_capacity(sorted_notes.len() * 2 + pedals.len() * 2);
    let mut last_end_ms = 0_i64;

    for i in 0..sorted_notes.len() {
        let n = &sorted_notes[i];
        let start_ms = n.start_time_ms as i64;
        let mut end_ms = (n.end_time_ms as i64).max(start_ms + 80);

        if let Some(next_same) = sorted_notes[i + 1..].iter().find(|m| m.pitch == n.pitch) {
            let next_start = next_same.start_time_ms as i64;
            if next_start > start_ms && end_ms > next_start {
                end_ms = next_start;
            }
        }
        last_end_ms = last_end_ms.max(end_ms);

        events.push(ScheduledMidiEvent {
            sample_pos: ms_to_sample(start_ms),
            kind: MidiScheduleKind::NoteOn {
                pitch: n.pitch,
                velocity: to_midi_velocity(n.velocity) as u8,
            },
        });
        events.push(ScheduledMidiEvent {
            sample_pos: ms_to_sample(end_ms),
            kind: MidiScheduleKind::NoteOff { pitch: n.pitch },
        });
    }

    for p in pedals {
        let start_ms = p.start_time_ms as i64;
        let end_ms = p.end_time_ms as i64;
        if end_ms > start_ms + 30 {
            last_end_ms = last_end_ms.max(end_ms);
            events.push(ScheduledMidiEvent {
                sample_pos: ms_to_sample(start_ms),
                kind: MidiScheduleKind::PedalOn,
            });
            events.push(ScheduledMidiEvent {
                sample_pos: ms_to_sample(end_ms),
                kind: MidiScheduleKind::PedalOff,
            });
        }
    }

    events.sort_by(|a, b| {
        a.sample_pos
            .cmp(&b.sample_pos)
            .then_with(|| a.kind.sort_rank().cmp(&b.kind.sort_rank()))
    });

    let end_sample = ms_to_sample(last_end_ms + RELEASE_TAIL_MS);
    (events, end_sample)
}

// ============================================================================
// Pure-Rust fallback harmonic synthesizer (only used if zero SF2 files exist)
// ============================================================================
#[derive(Debug, Clone)]
struct FallbackVoice {
    freq_hz: f32,
    velocity: f32,
    phase: f32,
    age_s: f32,
    duration_s: f32,
    release_s: f32,
    decay_rate: f32,
}

impl FallbackVoice {
    fn new(note: &NoteEvent) -> Self {
        let freq_hz = midi_to_hz(note.pitch);
        let duration_ms = note.end_time_ms.saturating_sub(note.start_time_ms).max(110);
        let pitch_norm = ((note.pitch as f32 - 21.0) / 87.0).clamp(0.0, 1.0);
        let decay_rate = 0.85 + pitch_norm * 2.8;
        Self {
            freq_hz,
            velocity: note.velocity.clamp(0.25, 1.0),
            phase: 0.0,
            age_s: 0.0,
            duration_s: duration_ms as f32 / 1000.0,
            release_s: 0.24,
            decay_rate,
        }
    }

    fn is_finished(&self) -> bool {
        self.age_s >= self.duration_s + self.release_s
    }

    fn next_sample(&mut self, dt: f32, nyquist: f32) -> f32 {
        let t = self.age_s;
        self.age_s += dt;
        let attack = (t / 0.0035).min(1.0);
        let sustain_decay = (-self.decay_rate * t).exp();
        let release = if t > self.duration_s {
            let r = (1.0 - (t - self.duration_s) / self.release_s).clamp(0.0, 1.0);
            r * r
        } else {
            1.0
        };
        let env = attack * sustain_decay * release * self.velocity;
        if env <= 1e-5 {
            self.phase = (self.phase + TAU * self.freq_hz * dt) % TAU;
            return 0.0;
        }
        let p = self.phase;
        let bright = 0.55 + 0.45 * self.velocity;
        let mut sig = p.sin();
        if self.freq_hz * 2.0 < nyquist {
            sig += 0.45 * bright * (2.0 * p).sin() * (-1.8 * t).exp();
        }
        if self.freq_hz * 3.0 < nyquist {
            sig += 0.22 * bright * (3.0 * p).sin() * (-3.4 * t).exp();
        }
        if self.freq_hz * 4.0 < nyquist {
            sig += 0.11 * bright * (4.0 * p).sin() * (-5.5 * t).exp();
        }
        self.phase = (self.phase + TAU * self.freq_hz * dt) % TAU;
        sig * env * 0.22
    }
}

enum SynthEngine {
    SoundFont {
        synth: Synthesizer,
        schedule: Vec<ScheduledMidiEvent>,
        next_ev_idx: usize,
        label: String,
    },
    Fallback {
        notes: Vec<NoteEvent>,
        next_note_idx: usize,
        voices: Vec<FallbackVoice>,
    },
}

/// Polyphonic acoustic grand piano note sequencer + stereo synthesizer.
pub struct SongSynth {
    engine: SynthEngine,
    sample_rate: u32,
    current_sample: i64,
    end_sample: i64,
    target_gain: f32,
    current_gain: f32,
}

impl SongSynth {
    /// Build a piano sequencer using the best available sampled Grand Piano SoundFont
    /// (falling back to the built-in synth if no `.sf2` exists).
    #[cfg(test)]
    pub fn new(notes: Vec<NoteEvent>, sample_rate: u32, lead_in_ms: i64) -> Self {
        Self::with_pedals(notes, Vec::new(), sample_rate, lead_in_ms)
    }

    /// Build a piano sequencer with both transcribed notes and detected sustain pedal events.
    pub fn with_pedals(
        notes: Vec<NoteEvent>,
        pedals: Vec<PedalEvent>,
        sample_rate: u32,
        lead_in_ms: i64,
    ) -> Self {
        if let Some((label, sf)) = load_best_piano_soundfont() {
            if let Ok(synth) = Self::with_soundfont(notes.clone(), pedals.clone(), sf, label, sample_rate, lead_in_ms) {
                return synth;
            }
        }
        Self::new_fallback(notes, sample_rate, lead_in_ms)
    }

    /// Build a piano sequencer explicitly backed by the given `SoundFont`.
    pub fn with_soundfont(
        mut notes: Vec<NoteEvent>,
        pedals: Vec<PedalEvent>,
        sound_font: Arc<SoundFont>,
        label: String,
        sample_rate: u32,
        lead_in_ms: i64,
    ) -> Result<Self> {
        notes.sort_by_key(|n| (n.start_time_ms, n.pitch));
        let sr = sample_rate.clamp(16_000, 192_000);
        let start_ms = initial_song_time_ms(&notes, lead_in_ms);
        let current_sample = (start_ms * sr as i64) / 1000;
        let (schedule, end_sample) = build_midi_schedule(&notes, &pedals, sr);

        let mut settings = SynthesizerSettings::new(sr as i32);
        settings.enable_reverb_and_chorus = true;
        settings.maximum_polyphony = 64;

        let mut synth = Synthesizer::new(&sound_font, &settings)
            .map_err(|e| anyhow::anyhow!("failed to initialize SoundFont synthesizer: {e}"))?;
        // Select Bank 0, Program 0 (Acoustic Grand Piano).
        synth.process_midi_message(0, 0xB0, 0, 0);
        synth.process_midi_message(0, 0xC0, 0, 0);
        // Subtle concert-hall reverb (CC 91) and natural loudness headroom.
        synth.process_midi_message(0, 0xB0, 91, 34);
        synth.process_midi_message(0, 0xB0, 7, 118);
        synth.set_master_volume(1.15);

        Ok(Self {
            engine: SynthEngine::SoundFont {
                synth,
                schedule,
                next_ev_idx: 0,
                label,
            },
            sample_rate: sr,
            current_sample,
            end_sample,
            target_gain: 1.0,
            current_gain: 1.0,
        })
    }

    /// Build a pure-Rust fallback sequencer (used when no `.sf2` is installed).
    pub fn new_fallback(mut notes: Vec<NoteEvent>, sample_rate: u32, lead_in_ms: i64) -> Self {
        notes.sort_by_key(|n| (n.start_time_ms, n.pitch));
        let start_ms = initial_song_time_ms(&notes, lead_in_ms);
        let last_end_ms = notes
            .iter()
            .map(|n| n.end_time_ms.max(n.start_time_ms + 120) as i64)
            .max()
            .unwrap_or(0)
            + RELEASE_TAIL_MS;

        let sr = sample_rate.max(8_000);
        let current_sample = (start_ms * sr as i64) / 1000;
        let end_sample = (last_end_ms * sr as i64) / 1000;

        Self {
            engine: SynthEngine::Fallback {
                notes,
                next_note_idx: 0,
                voices: Vec::new(),
            },
            sample_rate: sr,
            current_sample,
            end_sample,
            target_gain: 1.0,
            current_gain: 1.0,
        }
    }

    /// Set output volume level in `0.0..=1.0` (ramped smoothly per sample to avoid clicks).
    pub fn set_volume(&mut self, volume: f32) {
        let v = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        // Perceptual quadratic-ish curve so 50% feels naturally half as loud.
        self.target_gain = v * v.sqrt();
    }

    /// Human-readable name of the active piano sound engine.
    pub fn engine_label(&self) -> &str {
        match &self.engine {
            SynthEngine::SoundFont { label, .. } => label,
            SynthEngine::Fallback { .. } => "Built-in Synth (no SF2)",
        }
    }

    pub fn song_time_ms(&self) -> i64 {
        (self.current_sample * 1000) / self.sample_rate as i64
    }

    pub fn is_finished(&self) -> bool {
        match &self.engine {
            SynthEngine::SoundFont {
                schedule,
                next_ev_idx,
                ..
            } => self.current_sample >= self.end_sample && *next_ev_idx >= schedule.len(),
            SynthEngine::Fallback { voices, .. } => {
                self.current_sample >= self.end_sample && voices.is_empty()
            }
        }
    }

    /// Jump playback immediately to `target_ms`, flushing active voices & reverb tails cleanly
    /// and restoring sustain pedal state so audio continues seamlessly from the new position.
    pub fn seek_ms(&mut self, target_ms: i64) {
        let clamped_sample = ((target_ms * self.sample_rate as i64) / 1000)
            .clamp(-(self.sample_rate as i64 * 10), self.end_sample);
        self.current_sample = clamped_sample;

        match &mut self.engine {
            SynthEngine::SoundFont {
                synth,
                schedule,
                next_ev_idx,
                ..
            } => {
                synth.reset();
                synth.process_midi_message(0, 0xB0, 0, 0);
                synth.process_midi_message(0, 0xC0, 0, 0);
                synth.process_midi_message(0, 0xB0, 91, 34);
                synth.process_midi_message(0, 0xB0, 7, 118);

                let idx = schedule.partition_point(|ev| ev.sample_pos < clamped_sample);
                let mut pedal_down = false;
                for ev in &schedule[..idx] {
                    match ev.kind {
                        MidiScheduleKind::PedalOn => pedal_down = true,
                        MidiScheduleKind::PedalOff => pedal_down = false,
                        _ => {}
                    }
                }
                if pedal_down {
                    synth.process_midi_message(0, 0xB0, 64, 127);
                }
                *next_ev_idx = idx;
            }
            SynthEngine::Fallback {
                notes,
                next_note_idx,
                voices,
            } => {
                voices.clear();
                let target_u64 = target_ms.max(0) as u64;
                *next_note_idx = notes.partition_point(|n| n.start_time_ms < target_u64);
            }
        }
    }

    /// Render stereo `f32` audio into `left` and `right` (equal length) in `[-1.0, 1.0]`.
    /// Returns `true` once the song and its acoustic release tail have finished.
    pub fn render_stereo(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        let total = left.len().min(right.len());
        if total == 0 {
            return self.is_finished();
        }

        match &mut self.engine {
            SynthEngine::SoundFont {
                synth,
                schedule,
                next_ev_idx,
                ..
            } => {
                let mut offset = 0usize;
                while offset < total {
                    // Dispatch all MIDI events due at or before `current_sample`.
                    while *next_ev_idx < schedule.len()
                        && schedule[*next_ev_idx].sample_pos <= self.current_sample
                    {
                        match schedule[*next_ev_idx].kind {
                            MidiScheduleKind::NoteOn { pitch, velocity } => {
                                synth.note_on(0, pitch as i32, velocity as i32);
                            }
                            MidiScheduleKind::NoteOff { pitch } => {
                                synth.note_off(0, pitch as i32);
                            }
                            MidiScheduleKind::PedalOn => {
                                synth.process_midi_message(0, 0xB0, 64, 127);
                            }
                            MidiScheduleKind::PedalOff => {
                                synth.process_midi_message(0, 0xB0, 64, 0);
                            }
                        }
                        *next_ev_idx += 1;
                    }

                    // Step up to the next scheduled MIDI event (clamped to <= 128 samples for responsiveness).
                    let remaining = total - offset;
                    let chunk = if *next_ev_idx < schedule.len() {
                        let until_next = (schedule[*next_ev_idx].sample_pos - self.current_sample)
                            .max(1) as usize;
                        remaining.min(until_next).min(128)
                    } else {
                        remaining.min(128)
                    };

                    let l_slice = &mut left[offset..offset + chunk];
                    let r_slice = &mut right[offset..offset + chunk];
                    synth.render(l_slice, r_slice);

                    for (l, r) in l_slice.iter_mut().zip(r_slice.iter_mut()) {
                        self.current_gain += (self.target_gain - self.current_gain) * 0.004;
                        *l = soft_limit(*l * self.current_gain);
                        *r = soft_limit(*r * self.current_gain);
                    }

                    self.current_sample += chunk as i64;
                    offset += chunk;
                }
            }
            SynthEngine::Fallback {
                notes,
                next_note_idx,
                voices,
            } => {
                let sr = self.sample_rate as f32;
                let dt = 1.0 / sr;
                let nyquist = sr * 0.48;

                for i in 0..total {
                    let now_ms = (self.current_sample * 1000) / self.sample_rate as i64;
                    while *next_note_idx < notes.len()
                        && (notes[*next_note_idx].start_time_ms as i64) <= now_ms
                    {
                        voices.push(FallbackVoice::new(&notes[*next_note_idx]));
                        *next_note_idx += 1;
                    }
                    let mut mix = 0.0_f32;
                    for v in voices.iter_mut() {
                        mix += v.next_sample(dt, nyquist);
                    }
                    self.current_gain += (self.target_gain - self.current_gain) * 0.004;
                    let sample = (mix * self.current_gain).tanh();
                    left[i] = sample;
                    right[i] = sample;
                    self.current_sample += 1;
                }
                voices.retain(|v| !v.is_finished());
            }
        }

        self.is_finished()
    }

    /// Fill `out` with mono `f32` mixdown samples in `[-1.0, 1.0]`. Returns `true` once finished.
    #[cfg(test)]
    pub fn render_samples(&mut self, out: &mut [f32]) -> bool {
        let mut left = vec![0.0_f32; out.len()];
        let mut right = vec![0.0_f32; out.len()];
        let done = self.render_stereo(&mut left, &mut right);
        for (dst, (&l, &r)) in out.iter_mut().zip(left.iter().zip(right.iter())) {
            *dst = (l + r) * 0.5;
        }
        done
    }
}

/// Active demo playback session. Dropping this struct cleanly stops audio output immediately.
pub struct DemoPlaybackSession {
    #[allow(dead_code)]
    backend: PlaybackBackendHandle,
    synth: Arc<Mutex<SongSynth>>,
    song_time_ms: Arc<AtomicI64>,
    finished: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU32>,
    engine_label: String,
}

impl DemoPlaybackSession {
    /// Start playing `notes` (with optional sustain `pedals`) through the default audio output device.
    pub fn start(
        notes: Vec<NoteEvent>,
        pedals: Vec<PedalEvent>,
        lead_in_ms: i64,
        initial_volume: f32,
        wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self> {
        let initial_ms = initial_song_time_ms(&notes, lead_in_ms);
        let song_time_ms = Arc::new(AtomicI64::new(initial_ms));
        let finished = Arc::new(AtomicBool::new(false));
        let clamped_vol = initial_volume.clamp(0.0, 1.0);
        let volume_bits = Arc::new(AtomicU32::new(clamped_vol.to_bits()));

        let (backend, synth, engine_label) = start_playback_backend(
            notes,
            pedals,
            lead_in_ms,
            clamped_vol,
            Arc::clone(&song_time_ms),
            Arc::clone(&finished),
            Arc::clone(&volume_bits),
            wake_ui,
        )?;

        Ok(Self {
            backend,
            synth,
            song_time_ms,
            finished,
            volume_bits,
            engine_label,
        })
    }

    /// Update live Demo playback output volume (`0.0..=1.0`, smoothed click-free on audio thread).
    pub fn set_volume(&self, volume: f32) {
        let clamped = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.volume_bits.store(clamped.to_bits(), Ordering::Relaxed);
    }

    /// Seek live Demo playback immediately to `target_ms`.
    pub fn seek_ms(&self, target_ms: i64) {
        if let Ok(mut s) = self.synth.lock() {
            s.seek_ms(target_ms);
            self.song_time_ms.store(s.song_time_ms(), Ordering::Relaxed);
            self.finished.store(s.is_finished(), Ordering::Relaxed);
        }
    }

    /// Human-readable name of the active piano sound engine (e.g. `"Yamaha Grand Piano (SF2)"`).
    pub fn engine_label(&self) -> &str {
        &self.engine_label
    }

    /// Current playback position in song milliseconds (synced to audio output clock).
    pub fn song_time_ms(&self) -> i64 {
        self.song_time_ms.load(Ordering::Relaxed)
    }

    /// True once all transcribed notes and their release tails have finished playing.
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }
}

// ============================================================================
// Linux default backend: pure-Rust PulseAudio / PipeWire-Pulse STEREO playback
// ============================================================================
#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
struct PlaybackBackendHandle {
    stream: pulseaudio::PlaybackStream,
    _client: pulseaudio::Client,
}

#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
impl Drop for PlaybackBackendHandle {
    fn drop(&mut self) {
        let _ = futures_executor::block_on(self.stream.cork());
        let _ = futures_executor::block_on(self.stream.flush());
        let _ = futures_executor::block_on(self.stream.clone().delete());
    }
}

#[cfg(all(target_os = "linux", not(feature = "cpal-alsa")))]
#[allow(clippy::too_many_arguments)]
fn start_playback_backend(
    notes: Vec<NoteEvent>,
    pedals: Vec<PedalEvent>,
    lead_in_ms: i64,
    initial_volume: f32,
    song_time_ms: Arc<AtomicI64>,
    finished: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU32>,
    wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Result<(PlaybackBackendHandle, Arc<Mutex<SongSynth>>, String)> {
    use futures_executor::block_on;
    use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
    use pulseaudio::protocol::{
        ChannelMap, ChannelPosition, ChannelVolume, PlaybackStreamParams, Prop, Props,
        SampleFormat, SampleSpec,
    };
    use pulseaudio::AsPlaybackSource;
    use std::ffi::CString;

    let app_name = CString::new("piano-trainer-demo").expect("static CString");
    let client = pulseaudio::Client::from_env(app_name)
        .context("Audio output unavailable: could not connect to PulseAudio/PipeWire server")?;

    let server_info = block_on(client.server_info())
        .context("Audio output unavailable: failed to query audio server info")?;
    let sample_rate = if server_info.sample_spec.sample_rate > 0 {
        server_info.sample_spec.sample_rate
    } else {
        48_000
    };

    // Stereo Float32Le = 8 bytes per frame. ~66ms target buffer with ~16ms refills prevents
    // PulseAudio/PipeWire underruns & tempo jitter while keeping highway visuals smoothly synced.
    let target_bytes = ((sample_rate as usize / 15).max(1024) * 2 * std::mem::size_of::<f32>()) as u32;
    let min_req_bytes = (target_bytes / 4).max(512 * 8);

    let mut props = Props::new();
    props.set(
        Prop::ApplicationName,
        CString::new("Local Piano Trainer").unwrap(),
    );
    props.set(
        Prop::MediaName,
        CString::new("Acoustic Grand Piano Demo").unwrap(),
    );

    let params = PlaybackStreamParams {
        sample_spec: SampleSpec {
            format: SampleFormat::Float32Le,
            channels: 2,
            sample_rate,
        },
        channel_map: ChannelMap::new([ChannelPosition::FrontLeft, ChannelPosition::FrontRight]),
        sink_index: None,
        sink_name: server_info.default_sink_name,
        buffer_attr: BufferAttr {
            max_length: target_bytes * 4,
            target_length: target_bytes,
            pre_buffering: target_bytes,
            minimum_request_length: min_req_bytes,
            fragment_size: u32::MAX,
        },
        flags: StreamFlags {
            adjust_latency: true,
            ..Default::default()
        },
        cvolume: Some(ChannelVolume::norm(2)),
        props,
        ..Default::default()
    };

    let mut song_synth = SongSynth::with_pedals(notes, pedals, sample_rate, lead_in_ms);
    song_synth.set_volume(initial_volume);
    let label = song_synth.engine_label().to_string();
    let synth = Arc::new(Mutex::new(song_synth));
    let synth_cb = Arc::clone(&synth);

    // Pre-allocate scratch buffers outside the real-time audio callback to eliminate heap jitter.
    let scratch_cap = (target_bytes as usize / 8).max(4096);
    let mut left_scratch = vec![0.0_f32; scratch_cap];
    let mut right_scratch = vec![0.0_f32; scratch_cap];

    let callback = move |buf: &mut [u8]| -> usize {
        if finished.load(Ordering::Relaxed) {
            buf.fill(0);
            return 0;
        }

        let n_frames = buf.len() / 8;
        if n_frames == 0 {
            return 0;
        }
        if left_scratch.len() < n_frames {
            left_scratch.resize(n_frames, 0.0);
            right_scratch.resize(n_frames, 0.0);
        }
        let left = &mut left_scratch[..n_frames];
        let right = &mut right_scratch[..n_frames];
        left.fill(0.0);
        right.fill(0.0);

        let vol = f32::from_bits(volume_bits.load(Ordering::Relaxed));
        let done = if let Ok(mut s) = synth_cb.lock() {
            s.set_volume(vol);
            let done = s.render_stereo(left, right);
            song_time_ms.store(s.song_time_ms(), Ordering::Relaxed);
            done
        } else {
            true
        };

        for (dst, (&l, &r)) in buf
            .chunks_exact_mut(8)
            .zip(left.iter().zip(right.iter()))
        {
            dst[0..4].copy_from_slice(&l.to_le_bytes());
            dst[4..8].copy_from_slice(&r.to_le_bytes());
        }

        if done {
            finished.store(true, Ordering::Relaxed);
        }
        if let Some(wake) = &wake_ui {
            wake();
        }
        n_frames * 8
    };

    let stream = block_on(client.create_playback_stream(params, callback.as_playback_source()))
        .context("Audio output unavailable: failed to open playback stream")?;

    Ok((
        PlaybackBackendHandle {
            stream,
            _client: client,
        },
        synth,
        label,
    ))
}

// ============================================================================
// Cross-platform cpal output backend (Windows/macOS, or Linux with --features cpal-alsa)
// ============================================================================
#[cfg(any(not(target_os = "linux"), feature = "cpal-alsa"))]
struct PlaybackBackendHandle {
    _stream: cpal::Stream,
}

#[cfg(any(not(target_os = "linux"), feature = "cpal-alsa"))]
#[allow(clippy::too_many_arguments)]
fn start_playback_backend(
    notes: Vec<NoteEvent>,
    pedals: Vec<PedalEvent>,
    lead_in_ms: i64,
    initial_volume: f32,
    song_time_ms: Arc<AtomicI64>,
    finished: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU32>,
    wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Result<(PlaybackBackendHandle, Arc<Mutex<SongSynth>>, String)> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .context("Audio output unavailable: no default output device found")?;
    let supported = device
        .default_output_config()
        .context("Audio output unavailable: failed to query default output config")?;

    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let mut song_synth = SongSynth::with_pedals(notes, pedals, sample_rate, lead_in_ms);
    song_synth.set_volume(initial_volume);
    let label = song_synth.engine_label().to_string();
    let synth = Arc::new(Mutex::new(song_synth));
    let stream_config: cpal::StreamConfig = supported.clone().into();
    let err_fn = |err| {
        eprintln!("Demo playback stream error: {err}");
    };

    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            let synth_c = Arc::clone(&synth);
            let time_c = Arc::clone(&song_time_ms);
            let fin_c = Arc::clone(&finished);
            let vol_c = Arc::clone(&volume_bits);
            let wake_c = wake_ui.clone();
            device.build_output_stream(
                &stream_config,
                move |data: &mut [f32], _| {
                    let ch = channels.max(1);
                    let frames = data.len() / ch;
                    let mut left = vec![0.0_f32; frames];
                    let mut right = vec![0.0_f32; frames];
                    if !fin_c.load(Ordering::Relaxed) {
                        let vol = f32::from_bits(vol_c.load(Ordering::Relaxed));
                        if let Ok(mut s) = synth_c.lock() {
                            s.set_volume(vol);
                            let done = s.render_stereo(&mut left, &mut right);
                            time_c.store(s.song_time_ms(), Ordering::Relaxed);
                            if done {
                                fin_c.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                    for (frame, (&l, &r)) in data
                        .chunks_exact_mut(ch)
                        .zip(left.iter().zip(right.iter()))
                    {
                        if ch == 1 {
                            frame[0] = (l + r) * 0.5;
                        } else {
                            frame[0] = l;
                            frame[1] = r;
                            for extra in &mut frame[2..] {
                                *extra = (l + r) * 0.5;
                            }
                        }
                    }
                    if let Some(wake) = &wake_c {
                        wake();
                    }
                },
                err_fn,
                None,
            )?
        }
        cpal::SampleFormat::I16 => {
            let synth_c = Arc::clone(&synth);
            let time_c = Arc::clone(&song_time_ms);
            let fin_c = Arc::clone(&finished);
            let vol_c = Arc::clone(&volume_bits);
            let wake_c = wake_ui.clone();
            device.build_output_stream(
                &stream_config,
                move |data: &mut [i16], _| {
                    let ch = channels.max(1);
                    let frames = data.len() / ch;
                    let mut left = vec![0.0_f32; frames];
                    let mut right = vec![0.0_f32; frames];
                    if !fin_c.load(Ordering::Relaxed) {
                        let vol = f32::from_bits(vol_c.load(Ordering::Relaxed));
                        if let Ok(mut s) = synth_c.lock() {
                            s.set_volume(vol);
                            let done = s.render_stereo(&mut left, &mut right);
                            time_c.store(s.song_time_ms(), Ordering::Relaxed);
                            if done {
                                fin_c.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                    let to_i16 = |v: f32| (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                    for (frame, (&l, &r)) in data
                        .chunks_exact_mut(ch)
                        .zip(left.iter().zip(right.iter()))
                    {
                        if ch == 1 {
                            frame[0] = to_i16((l + r) * 0.5);
                        } else {
                            frame[0] = to_i16(l);
                            frame[1] = to_i16(r);
                            let mono = to_i16((l + r) * 0.5);
                            for extra in &mut frame[2..] {
                                *extra = mono;
                            }
                        }
                    }
                    if let Some(wake) = &wake_c {
                        wake();
                    }
                },
                err_fn,
                None,
            )?
        }
        other => anyhow::bail!("Unsupported output sample format: {other:?}"),
    };

    stream
        .play()
        .context("Audio output unavailable: failed to start output stream")?;
    Ok((PlaybackBackendHandle { _stream: stream }, synth, label))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::detector::{PitchDetectorConfig, RealtimePitchDetector};
    use std::time::Duration;

    #[test]
    fn song_synth_renders_correct_pitch_and_finishes_cleanly() {
        let notes = vec![NoteEvent {
            pitch: 69, // A4 (440 Hz)
            start_time_ms: 100,
            end_time_ms: 450,
            velocity: 0.9,
        }];
        let sr = 48_000u32;
        let mut synth = SongSynth::new(notes, sr, 100);
        assert_eq!(synth.song_time_ms(), 0);

        // First 80ms before note onset -> silence.
        let mut lead_buf = vec![0.0_f32; (sr as usize * 80) / 1000];
        assert!(!synth.render_samples(&mut lead_buf));
        assert!(lead_buf.iter().all(|&s| s.abs() < 1e-6));

        // Advance into the active note and capture a pitch-detection window.
        let mut skip = vec![0.0_f32; (sr as usize * 60) / 1000];
        synth.render_samples(&mut skip);
        let mut note_buf = vec![0.0_f32; 4096];
        synth.render_samples(&mut note_buf);

        let peak = note_buf.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.03 && peak <= 1.0, "peak={peak} ({})", synth.engine_label());

        let mut det = RealtimePitchDetector::new(PitchDetectorConfig {
            sample_rate: sr,
            ..Default::default()
        });
        let detected = det
            .detect_window(&note_buf, 160)
            .expect("synth note should be clearly pitched");
        assert_eq!(detected.pitch, 69);

        // Drain rest of song + release tail until finished.
        let mut drain = vec![0.0_f32; 4096];
        let mut finished = false;
        for _ in 0..40 {
            if synth.render_samples(&mut drain) {
                finished = true;
                break;
            }
        }
        assert!(finished);
    }

    #[test]
    fn midi_schedule_orders_note_off_before_retrigger_note_on() {
        let notes = vec![
            NoteEvent {
                pitch: 60,
                start_time_ms: 0,
                end_time_ms: 500,
                velocity: 0.8,
            },
            NoteEvent {
                pitch: 60,
                start_time_ms: 500,
                end_time_ms: 900,
                velocity: 0.8,
            },
        ];
        let (schedule, _) = build_midi_schedule(&notes, &[], 48_000);
        // At 500ms (24_000 samples), NoteOff MUST precede NoteOn so the re-strike sounds!
        let at_500: Vec<MidiScheduleKind> = schedule
            .iter()
            .filter(|e| e.sample_pos == 24_000)
            .map(|e| e.kind)
            .collect();
        assert_eq!(at_500.len(), 2);
        assert!(matches!(at_500[0], MidiScheduleKind::NoteOff { pitch: 60 }));
        assert!(matches!(at_500[1], MidiScheduleKind::NoteOn { pitch: 60, .. }));
    }

    #[test]
    fn song_synth_seek_jumps_forward_and_backward_cleanly() {
        let notes = vec![
            NoteEvent { pitch: 60, start_time_ms: 500, end_time_ms: 900, velocity: 0.8 },
            NoteEvent { pitch: 67, start_time_ms: 2000, end_time_ms: 2600, velocity: 0.8 },
        ];
        let mut synth = SongSynth::new(notes, 48_000, 500);
        synth.seek_ms(1950);
        assert_eq!(synth.song_time_ms(), 1950);

        let mut buf = vec![0.0_f32; 4800];
        synth.render_samples(&mut buf);
        let peak = buf.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.02, "expected G4 audio after forward seek, peak={peak}");

        synth.seek_ms(100);
        assert_eq!(synth.song_time_ms(), 100);
        let mut quiet = vec![0.0_f32; 2400];
        synth.render_samples(&mut quiet);
        let quiet_peak = quiet.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(quiet_peak < 1e-4, "expected silence after rewinding before first note, peak={quiet_peak}");
    }

    #[test]
    fn song_synth_volume_scales_and_mutes_cleanly() {
        let notes = vec![NoteEvent {
            pitch: 69,
            start_time_ms: 0,
            end_time_ms: 600,
            velocity: 0.9,
        }];
        let mut loud = SongSynth::new(notes.clone(), 48_000, 0);
        loud.set_volume(1.0);
        let mut loud_buf = vec![0.0_f32; 4800];
        loud.render_samples(&mut loud_buf);
        let loud_peak = loud_buf.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));

        let mut muted = SongSynth::new(notes, 48_000, 0);
        muted.set_volume(0.0);
        // Let the smooth ramp settle (~25ms), then verify silence.
        let mut ramp = vec![0.0_f32; 2400];
        muted.render_samples(&mut ramp);
        let mut silent_buf = vec![0.0_f32; 2400];
        muted.render_samples(&mut silent_buf);
        let silent_peak = silent_buf.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));

        assert!(loud_peak > 0.05, "loud_peak={loud_peak}");
        assert!(silent_peak < 1e-4, "silent_peak={silent_peak}");
    }

    #[test]
    fn midi_schedule_clamps_overlapping_same_pitch_note_off_before_fresh_note_on() {
        let notes = vec![
            NoteEvent { pitch: 60, start_time_ms: 0, end_time_ms: 600, velocity: 0.8 },
            NoteEvent { pitch: 60, start_time_ms: 400, end_time_ms: 900, velocity: 0.8 },
        ];
        let (schedule, _) = build_midi_schedule(&notes, &[], 48_000);
        // The first note's NoteOff must be clamped to 400ms (19_200 samples), NOT 600ms,
        // so it never cuts off the second note after it starts!
        let note_offs: Vec<i64> = schedule
            .iter()
            .filter(|e| matches!(e.kind, MidiScheduleKind::NoteOff { pitch: 60 }))
            .map(|e| e.sample_pos)
            .collect();
        assert_eq!(note_offs, vec![19_200, 43_200]);
    }

    #[test]
    fn song_synth_renders_dense_sustained_chords_faster_than_realtime() {
        let notes: Vec<NoteEvent> = [36u8, 48, 55, 60, 64, 67, 72, 76]
            .iter()
            .flat_map(|&p| {
                [
                    NoteEvent { pitch: p, start_time_ms: 0, end_time_ms: 800, velocity: 0.75 },
                    NoteEvent { pitch: p, start_time_ms: 400, end_time_ms: 1200, velocity: 0.75 },
                ]
            })
            .collect();
        let pedals = vec![PedalEvent { start_time_ms: 0, end_time_ms: 1200 }];
        let sr = 48_000u32;
        let mut synth = SongSynth::with_pedals(notes, pedals, sr, 0);
        synth.seek_ms(0);
        let mut left = vec![0.0_f32; sr as usize];
        let mut right = vec![0.0_f32; sr as usize];

        let t0 = std::time::Instant::now();
        synth.render_stereo(&mut left, &mut right);
        let elapsed_ms = t0.elapsed().as_secs_f32() * 1000.0;
        // Must render 1000ms of 16-voice sustained piano well under 250ms even in debug builds!
        assert!(
            elapsed_ms < 250.0,
            "1s of sustained piano audio took {elapsed_ms:.1}ms (risk of audio underrun/tempo drift!)"
        );
    }

    #[test]
    fn demo_playback_session_starts_and_stops_without_panic() {
        let notes = vec![NoteEvent {
            pitch: 60,
            start_time_ms: 0,
            end_time_ms: 200,
            velocity: 0.5,
        }];
        match DemoPlaybackSession::start(notes, Vec::new(), 100, 0.8, None) {
            Ok(session) => {
                std::thread::sleep(Duration::from_millis(30));
                drop(session);
            }
            Err(err) => {
                assert!(!err.to_string().is_empty());
            }
        }
    }
}
