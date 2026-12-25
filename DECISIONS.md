# Decisions

## 2026-12-25: Use `basic-pitch-rs` v0.2 for transcription
- Reason: Pure Rust port of Spotify Basic Pitch (`basic-pitch-rs = "0.2"`, library name `basic_pitch`), available on crates.io with `tract` + `bundled-model` features. Embeds `nmp.onnx` (~230 KB), requires no Python or external ONNX Runtime, and works completely offline.
- Trade-off: `tract` is somewhat slower than ONNX Runtime on CPU, but supports multi-threading via `BasicPitch::with_threads` and easily meets offline desktop needs.
- Detail: Expects mono `f32` audio at 22,050 Hz without gain normalization.

## 2026-12-25: Support FLAC in addition to WAV and MP3
- Reason: User requested FLAC support alongside WAV and MP3.
- Implementation: Enable `symphonia` features `["mp3", "wav", "pcm", "flac"]` and include `.flac` in the file picker filter.

## 2026-12-25: Use `pitch-detection` crate (`McLeodDetector`) for real-time mic pitch detection
- Reason: `yinfft` is not published on crates.io. `pitch-detection` v0.3 provides pure-Rust FFT-accelerated McLeod Pitch Method (`McLeodDetector`) and YIN (`YINDetector`) with configurable power and clarity (confidence) thresholds (default clarity 0.7) at arbitrary sample rates.
- Trade-off: Monophonic only (matching MVP scope); polyphonic mic detection remains out of scope for MVP.

## 2026-12-25: Pure-Rust `pulseaudio` backend by default on Linux; `cpal` on non-Linux and via optional `cpal-alsa` feature
- Reason: `cpal` on Linux unconditionally depends on `alsa-sys`, which requires system `libasound2-dev` (`alsa.pc`) headers that are not installed on this development machine. Meanwhile, the host runs PipeWire with PulseAudio compatibility (`/run/user/$UID/pulse/native`).
- Implementation: Use the pure-Rust `pulseaudio` v0.3 crate (the same native protocol crate used internally by `cpal` v0.18's PulseAudio host) by default on Linux so builds succeed offline with zero extra C dev packages. Keep `cpal` as the default backend on Windows/macOS and opt-in on Linux via `--features cpal-alsa`.

## 2026-12-25: MVP Practice Defaults (from PRD Section 9)
- Pitch tolerance: exact MIDI match by default (configurable to ±1 semitone in `ComparatorConfig`).
- Progression mode: wait-for-user mode with a "Skip" button and "Restart" button.
- Chords in target notes: group simultaneous target notes (within onset window), highlight all keys in the chord on the keyboard, and require the highest note (melody note) to be played to advance (consistent with monophonic mic input).

## 2026-12-25: Phase 8 Dark Palette & Bundled Typography
- Palette: Tokyo Night / Catppuccin-inspired dark theme (`#1e1e2e` background, `#282a36` panels, `#313444` interactive surfaces, `#7aa2f7` target accent, `#9ece6a` hit success, `#f7768e` wrong error, `#e0af68` missed amber, `#c0caf5` primary text).
- Fonts: Embedded `Inter-Regular.ttf` (Proportional) and `JetBrainsMono-Regular.ttf` (Monospace for note names, timestamps, and score) via `include_bytes!` while keeping egui's default fonts as fallbacks for symbol coverage.
- Animations: All key transitions (~150ms fade), flashes (~320ms), wrong-hit shakes (~200ms damped sine), score pops, and floating `✓ +1` popups are driven by `ctx.input(|i| i.time)` so animations are strictly framerate-independent.

## 2026-12-25: Phase 9 Falling Notes Game Mode Design
- Shared engine primitives: Extracted pure `pitch_matches`, `is_within_timing_window`, `is_past_miss_window`, `is_in_cooldown`, and `group_into_steps` into `src/engine/comparator.rs` so both `NoteComparator` (Practice mode) and `GameEngine` (Game mode) share identical matching, chord-grouping, and semitone-tolerance rules without duplication.
- Look-ahead & lead-in: Default look-ahead window is `3000ms` (constant scroll velocity `highway_height / 3000.0 px/ms`). Game starts with a `2000ms` lead-in (`song_time_ms` starts at `-2000`) so the opening notes scroll smoothly into view instead of appearing abruptly at the hit line.
- Wrong-hit behavior in Game Mode: When a wrong pitch is detected while an active block is inside the `±150ms` hit window, the played key and active block shake red (`NoteStatus::WrongPitch`) and the engine keeps waiting until either the player hits the right pitch before timeout or the note expires as `Missed` past `+150ms`. Premature wrong strikes outside any hit window shake the played key without falsely penalizing upcoming blocks.
- Block color scheme: Split at Middle C (MIDI 60) — Left Hand (`pitch < 60`) in `#7aa2f7` blue and Right Hand (`pitch >= 60`) in `#9ece6a` green, with slightly deeper shades for black keys and semi-transparent alpha (~205/255) so overlapping notes remain legible. Active (closest unresolved) blocks get a bright outline and subtle outer glow.

## 2026-12-25: Game Mode Wait-for-Note Pausing & Demo Auto-Play Synth
- Wait-for-Note default in Game Mode: Per user feedback, falling notes scroll smoothly toward the hit line and pause right on the hit line (`song_time_ms` clamped to `active_step.start_time_ms()`) until the player plays the matching pitch via microphone (or clicks `Skip`). Playing within `±150ms` early hits seamlessly without pausing. A separate monotonic `visual_time_ms` clock ensures wrong-pitch red shakes and hit sparkles always animate smoothly even while `song_time_ms` is paused.
- Demo Auto-Play (`Play Demo`): Built a pure-Rust polyphonic additive piano synthesizer (`src/audio/synth.rs`) outputting through `pulseaudio` (Linux default) or `cpal` (non-Linux / `--features cpal-alsa`), requiring zero extra dependencies or SoundFont files. The highway and keyboard synchronize directly to the synthesizer's audio clock so users can audibly verify the transcribed notes before playing.

## 2026-12-25: Phase 10 Fixed Bottom Bar & HTDemucs AI Piano Isolation
- Bottom bar stability: Moved transport buttons (`Start`/`Stop`, `Play Demo`/`Stop Demo`, `Skip`, `Restart`) into a fixed-width (`340px`) left-aligned container ahead of fixed-width (`190px` Target/Playing, `105px` Score) readouts with text truncation, so changing chord names or score pop animations can never shift clickable buttons.
- AI Piano Isolation (HTDemucs): Added `stem-splitter-core` v1.3 (`default-features = false`, CPU ONNX Runtime) to extract `Stem::Other` (stripping vocals, drums, and bass) before Basic Pitch runs. Enabled by default via the `AI Piano Isolation` checkbox in the top bar; caches `htdemucs.ort` (~200 MB) locally on first run and automatically falls back to a pure-Rust 26–4300 Hz piano-band biquad filter if offline before the model is cached.
- Piano post-processing (`src/transcription/refine.rs`): Tuned Basic Pitch (`onset_threshold = 0.50`, `frame_threshold = 0.35`, `minimum_note_length_ms = 135`, `bend_offset = -1`) and added pitch-bend stability filtering (rejects residual vocal vibrato/glides), harmonic overtone de-ghosting (+12/+19/+24), adaptive weak-bleed velocity flooring, same-pitch stutter merging, and a 5-note per-chord polyphony cap.

## 2026-12-25: Waveform-Verified Piano Transcription Calibration (A/B Tested on Real Song)
- Diagnosis on *Harum Manis — Tubuh Yang Padam Tersulut* (FLAC, 3:36): Listening A/B confirmed HTDemucs `Stem::Other` cleanly removed vocals, drums, and bass, while raw Basic Pitch still produced 463 notes in the first 95s due to four failure modes:
  1. **0ms-gap sustain splits & sympathetic sustain-pedal re-triggers** (e.g., a single held `G3` split into two back-to-back notes; held pedal notes re-triggered with `onset ≈ 0.48–0.56` when another key was struck).
  2. **Silence / room-rumble hallucinations** (e.g., `G1` detected at 1.04s during silence due to Basic Pitch's per-window CQT normalization).
  3. **Sub-harmonic octave ghosts** (`C3`, `G3`, `F2` hallucinated an octave below real notes with actual `f0` magnitude 10–20× weaker than `2*f0`).
  4. **Upper-octave overtone ghosts** (`G5`, `F5`) and clipped fast arpeggios (`minimum_note_length_ms = 135` was too long for rapid runs).
- Solution (`src/transcription/refine.rs`):
  - Set `infer_onsets = false`, `melodia_trick = false`, `minimum_note_length_ms = 85.0` so fast arpeggios are captured only when backed by genuine neural onsets (`posteriorgrams.onset`).
  - Added direct waveform verification per candidate note: local RMS silence gate (`local_rms_ratio >= 0.055`), Hann-windowed Goertzel `f0` & `2*f0` peak magnitude checks (kills sub-harmonic ghosts while preserving pianissimo passages via local-RMS scaling), neural `onset_peak` gate (`>= 0.72` for crisp strikes, `>= 0.46` + `vel >= 0.56` for soft legato), sustain-split merging (`gap <= 55ms && onset_peak < 0.78`), and bidirectional harmonic de-ghosting (`+12/+19/+24` and `-12/-24`).
  - Result on the 95s benchmark clip: reduced noisy 463 notes to 221 clean, musical piano notes matching the original recording across both the solo piano intro and the full-band verse.
  - Also upgraded `PianoVoice` in `src/audio/synth.rs` (3.5ms hammer attack, velocity-scaled harmonic brightness, quadratic pedal-like damper release) for more natural Demo Auto-Play listening.

## 2026-12-25: Phase 11 Real Sampled Acoustic Grand Piano (`rustysynth`) & Dedicated High-Res Piano Transcription Engine (ByteDance ONNX)
- **Acoustic Grand Piano Sound Engine (`src/audio/synth.rs`)**:
  - Replaced the additive 5-sine Demo synthesizer with `rustysynth` v1.3 (pure Rust SoundFont 2 synthesizer, zero C dependencies) rendering true **stereo** 48 kHz acoustic grand piano audio with MIDI sustain pedal (`CC 64`) and concert reverb (`CC 91`).
  - SoundFont resolution order: (1) `PIANO_TRAINER_SF2` env override, (2) cached **FreePats Yamaha Disklavier Pro Acoustic Grand Piano** (`~/.cache/piano-trainer/soundfonts/YDP-GrandPiano.sf2`, CC-BY 3.0, auto-downloaded & decompressed in pure Rust via `bzip2-rs` + `tar`), (3) OS system SoundFonts (`FluidR3_GM.sf2`, `GeneralUser_GS.sf2`, `default-GM.sf2`, `TimGM6mb.sf2`), (4) built-in pure-Rust harmonic synth fallback if completely offline with no SF2 installed.
- **Dedicated High-Resolution Piano Transcription Engine (`src/transcription/piano_onnx.rs`)**:
  - Evaluated `htdemucs_6s` vs dedicated piano transcription models. Kept 4-stem HTDemucs (`Stem::Other`) for clean vocal/drum/bass removal and upgraded the transcription stage from generic polyphonic Basic Pitch to **ByteDance's High-Resolution Piano Transcription CRNN** (Kong et al., IEEE/ACM TASLP 2021, MAESTRO note F1 = 96.77%, pedal F1 = 91.86%, CC-BY 4.0 ONNX export `piano_transcription.onnx`, ~148 MB).
  - Reuses the exact `ort = "=2.0.0-rc.11"`, `reqwest`, and `directories` crates already pulled in by `stem-splitter-core` (zero extra C/Python dependencies).
  - Implements exact Kong et al. 16 kHz resampling, 100ms lead-in padding (so `t = 0.000s` notes aren't skipped by `neighbour = 2`), 10-second 50%-overlap enframing/deframing, monotonic parabolic peak-picking (`RegressionPostProcessor`), sustain pedal detection (`PedalEvent`), and a local waveform RMS silence gate (`min_local_rms_ratio = 0.035`, `onset_threshold = 0.35`, `min_velocity = 0.14`) to eliminate room-noise/footstep ghosts at song boundaries.
  - A/B listening verified on *Harum Manis — Tubuh Yang Padam Tersulut* across solo piano intro (`0:00–0:45`), full-band verse (`1:05–1:35`), roaring bowed-violin/string climax (`2:25–3:20`), and quiet solo outro (`3:15–3:36`): captures every grace note, tremolo, chord voicing, and sustain pedal lift while naturally ignoring bowed violins, vocals, drums, and bass.
  - Keeps our waveform-verified `basic-pitch-rs` pipeline as a seamless automatic offline fallback if `piano_transcription.onnx` is not yet cached and no network is available.

## 2026-12-25: Phase 12 Dedicated 6-Stem Piano Isolation (`htdemucs_6s`), Cross-Stem Vocal Rejection & Scrubbable Timeline Seek Bar
- **True Piano-Only Extraction (`htdemucs_6s_fp16weights.onnx`)**:
  - Upgraded from 4-stem `Stem::Other` (which still mixed piano together with guitars, strings, synths, and occasional vocal-reverb bleed) to **Meta's 6-stem `htdemucs_6s`** (`StemSplitio/htdemucs-6s-onnx`, MIT license, 131 MB fp16-weights ONNX) which outputs `[drums, bass, other, vocals, guitar, piano]`.
  - Extracts BOTH the dedicated `piano` stem (index 5) AND the time-aligned `vocals` stem (index 3) in a single forward pass using our existing `ort` crate, with automatic fallback to 4-stem `stem-splitter-core` (`Other` + `Vocals`) and offline DSP if uncached/offline.
- **Cross-Stem Vocal-Bleed Rejection (`filter_vocal_bleed`)**:
  - For every candidate note in the human singing range (`75–1250 Hz`), compares Hann-windowed Goertzel `f0` energy in the `piano` stem against a ±25-cent vibrato window in the `vocals` stem.
  - Rejects notes dominated by vocal leakage (`mag_vocals > mag_piano * 1.65`, or `mag_vocals > mag_piano * 1.10 && velocity < 0.65`) while preserving genuine piano strikes played simultaneously with or in unison with the singer.
- **Scrubbable Timeline Seek Bar**:
  - Added a dedicated custom-painted timeline slider (rail + subtle piano-note activity ticks + draggable circular thumb with hover/drag glow + floating hover timestamp + `MM:SS / MM:SS` labels) right above the bottom transport bar.
  - Seeking works live across **Demo Auto-Play** (calls `rustysynth::Synthesizer::reset()` to flush ringing voices & reverb tails cleanly, restores MIDI sustain pedal state, and jumps both audio and highway), **Game Mode** (rewinding restores future notes back to `Pending` so players can loop hard sections), and **Practice Mode** (jumps to the first step at or after the chosen timestamp). Starting Demo or Game after manually scrubbing honors the chosen timestamp instead of forcing a reset to `00:00`.
