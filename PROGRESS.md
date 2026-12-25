# Progress

## Phase 1: Project Setup
- [x] Cargo project initialized
- [x] Dependencies added to Cargo.toml
- [x] Module structure created
- [x] Progress tracking files created

## Phase 2: Audio Loading
- [x] WAV loader implemented
- [x] MP3 loader implemented
- [x] FLAC loader implemented
- [x] Stereo-to-mono downmix
- [x] Unit tests for loader

## Phase 3: Transcription
- [x] basic-pitch-rs (or CLI wrapper) integrated
- [x] Transcription runs on background thread
- [x] Output converted to Vec<NoteEvent>
- [x] Notes filtered to piano range and sorted

## Phase 4: Piano UI
- [x] 88-key keyboard rendered with correct layout
- [x] Key highlighting logic (target / correct / wrong)
- [x] Status bar with target note and score

## Phase 5: Microphone + Pitch Detection
- [x] Audio input capture working (PulseAudio on Linux / cpal)
- [x] Monophonic pitch detector implemented
- [x] DetectedNote events emitted with confidence threshold

## Phase 6: Comparison Engine
- [x] Note matching logic with tolerance window
- [x] Score tracking
- [x] Wait-for-user advance logic

## Phase 7: Integration
- [x] End-to-end flow works: load -> transcribe -> practice
- [x] Verified with synthesized multi-note FLAC/WAV songs & 3-minute release benchmark (4.29s)
- [x] KNOWN_ISSUES.md updated with findings

## Phase 8: UI Polish
- [x] Dark theme palette (`#1e1e2e` bg, `#282a36` panels, `#7aa2f7`/`#9ece6a`/`#f7768e` accents) & rounded styling
- [x] Bundled Inter + JetBrains Mono fonts via `include_bytes!` + `FontDefinitions`
- [x] Redesigned top bar (title, primary Load Audio button, file metadata pill, status pill & progress bar)
- [x] Redesigned bottom bar (large target note readout, animated score pop, transport buttons, feedback & progress)
- [x] Realistic 88-key piano keyboard (shadows, 60% black keys, fallboard shadow, subtle C1–C8 labels)
- [x] Time-based animations in `ui/anim.rs` (150ms target fade, pressed state, green glow + `✓ +1` popup, red 200ms shake, missed flash)

## Phase 9: Game Mode
- [x] Shared comparison helpers extracted for both Practice and Game modes
- [x] Practice vs Game mode toggle in top bar
- [x] Falling notes highway (`ui/highway.rs`, 60% highway / 40% piano split, hit line, key-aligned blocks)
- [x] Time-based scrolling (3000ms look-ahead, duration-scaled height, hand/octave colors, active glow)
- [x] Game clock & Wait-for-Note pausing (blocks pause at hit line until matching mic input or Skip)
- [x] Demo Auto-Play mode with built-in polyphonic piano synth (`audio/synth.rs`) synced to highway & keyboard
- [x] End-of-game results screen (score, accuracy %, Play Again button)
- [x] Unit tests for highway timing math, piano synth, Wait-for-Note pausing, and Demo sync

## Phase 10: UI Stability & AI Piano Isolation
- [x] Fixed bottom bar layout jitter (anchored transport controls on left + fixed-width Target/Playing & Score containers)
- [x] Integrated Meta HTDemucs neural stem separation (`stem-splitter-core`) to isolate piano (`Stem::Other`) and strip vocals, drums, and bass
- [x] Added piano-focused Basic Pitch tuning & post-processing (`src/transcription/refine.rs`: pitch-stability vocal rejection, harmonic overtone de-ghosting, weak bleed floor, stutter merge, 5-note chord cap)
- [x] Added offline DSP piano-band fallback & verified live HTDemucs ONNX inference + model caching
- [x] A/B calibrated transcription on real song (*Harum Manis — Tubuh Yang Padam Tersulut*): added neural `onset_peak` + waveform RMS/Goertzel spectral verification (`f0` & `2*f0`), sustain-split merging, sub-harmonic & overtone de-ghosting, and upgraded acoustic piano synth timbre

## Phase 11: Real Sampled Grand Piano Engine & Dedicated High-Res Piano AI
- [x] Integrated `rustysynth` (pure-Rust SoundFont 2 engine) with stereo 48 kHz acoustic grand piano playback, MIDI sustain pedal (CC 64), velocity curves, and concert reverb (`src/audio/synth.rs`)
- [x] Added automatic SoundFont discovery & caching: FreePats Yamaha Disklavier Pro Grand Piano (`YDP-GrandPiano.sf2`, CC-BY 3.0) with system SF2 (`FluidR3`/`TimGM6mb`/`default-GM`) and pure-Rust fallback synth
- [x] Integrated ByteDance High-Resolution Piano Transcription ONNX (`src/transcription/piano_onnx.rs`, Kong et al. 2021, MAESTRO note F1 = 96.77%, CC-BY 4.0) via existing `ort` runtime with auto-caching, 50% overlap deframing, sub-frame onset/offset regression, sustain pedal detection, and silence RMS gating
- [x] Wired full pipeline: HTDemucs AI Piano Isolation -> ByteDance High-Res Piano AI (with automatic Basic Pitch + waveform verification offline fallback) -> Yamaha Grand Piano SF2 Demo playback with real sustain pedals
- [x] A/B ear-verified on full *Harum Manis* (intro solo piano, full-band verse, roaring bowed-violin climax, and quiet solo outro) and added unit + live round-trip tests

## Phase 12: Precision Accuracy Polish (Sheet-Music Calibrated) & Timeline Seek Bar
- [x] Kept superior 4-stem HTDemucs (`Stem::Other`) piano fidelity and extended `isolate_piano_stem` (`src/transcription/isolate.rs`) to also return time-aligned `Stem::Vocals` from the same single forward pass (zero extra inference time)
- [x] Added acoustic-verified **Mask-Pump Stutter Merger** (`merge_mask_pump_stutters` in `src/transcription/piano_onnx.rs`) measuring narrowband `f0` attack jumps across onset boundaries to merge vocal-separation amplitude-dip re-triggers and remove <65ms micro-blips while preserving real repeated chords & tremolos
- [x] Added precision **Cross-Stem Vocal-Bleed Filter** (`filter_vocal_bleed`) comparing `Stem::Other` vs ±25-cent vibrato `Stem::Vocals` energy to reject leaked vocal melody notes without touching real piano chords
- [x] Added custom scrubbable **Timeline Seek Bar** (`draw_timeline_bar` in `src/ui/status.rs`: horizontal track + piano-activity tick marks + draggable circular knob + hover timestamp badge + `MM:SS / MM:SS` readout) wired across Demo (`SongSynth::seek_ms` with full voice+reverb reset & pedal sync), Game Mode (`GameEngine::seek_to_ms`), and Practice Mode (`NoteComparator::seek_to_ms`)
- [x] Calibrated & A/B verified against both *Harum Manis — Tubuh Yang Padam Tersulut* and *Bruno Mars — When I Was Your Man* (with official 6-page sheet music ground truth)
- [x] Added audio sound level controls: click-free live Demo output volume slider + mute toggle in the timeline bar (`src/audio/synth.rs`, `src/ui/status.rs`) and real-time smoothed microphone input level meter with trigger-threshold marker (`src/audio/mic.rs`, `src/ui/status.rs`)
- [x] Upgraded High-Res Piano AI post-processing (`src/transcription/piano_onnx.rs`) to a 6-stage neural+acoustic refinement pipeline (`DecodedPianoNote` preserving `onset_peak`, `early_frame_mean` over first 500ms, `full_frame_mean`, Goertzel `f0`/`2f0`, and `attack_ratio`): silence/early-frame/micro-blip gate, chord-aware cross-stem vocal-bleed rejection, neural+acoustic mask-pump stutter merger, chord/legato-aware neural onset gate, simultaneous overtone (`+12/+19/+24`) & sub-octave (`-12`) de-ghosting, and isolated micro-ghost cleanup; end-to-end ear-verified across both full 3.5-minute FLAC songs (*When I Was Your Man* 608 -> 418 notes on `0..75s`, 1,186 clean notes full song; *Harum Manis* 405 -> 343 notes on `0..95s`, 893 clean notes full song)
- [x] Fixed playback tempo/continuity & chord-recall regressions (v4): added `[profile.dev.package.rustysynth]` `opt-level = 3` (plus `symphonia` & `pitch-detection` `opt-level = 2`) in `Cargo.toml`, zero-alloc pre-allocated 66ms PulseAudio buffers + `maximum_polyphony = 64` + overlapping same-pitch `NoteOff` clamping in `src/audio/synth.rs`, exact `f64` fractional ms frame clock in `src/app.rs`, and restored real chord fifths (`+19`), double-octaves (`+24`), repeated chord downbeats, and unison chord tones in `src/transcription/piano_onnx.rs` (stereo L/R A/B verified against both original FLACs & 6-page sheet music)
