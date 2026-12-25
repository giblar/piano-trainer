# TODO

## Completed: Phase 12 — Dedicated 6-Stem Piano Extraction, Vocal Rejection & Seek Bar
- [x] Add `load_audio_stereo` in `src/audio/loader.rs` for native stereo HTDemucs 6-stem separation
- [x] Implement HTDemucs 6-stem ONNX (`htdemucs_6s_fp16weights.onnx`, MIT) in `src/transcription/isolate.rs` extracting dedicated `piano` (index 5) and aligned `vocals` (index 3) stems in a single pass with automatic 4-stem & offline DSP fallbacks
- [x] Add cross-stem vocal-bleed filter (`filter_vocal_bleed` in `src/transcription/piano_onnx.rs`) rejecting notes whose fundamental energy is dominated by the vocals stem
- [x] Add `SongSynth::seek_ms` / `DemoPlaybackSession::seek_ms`, `GameEngine::seek_to_ms`, and `NoteComparator::seek_to_ms`
- [x] Add custom scrubbable timeline seek bar (track line + draggable circular knob + note activity ticks + hover timestamp) in `src/ui/status.rs` & wire into `src/app.rs`

## Completed: Phase 11 — Real Grand Piano SoundFont Engine & High-Res Piano AI
- [x] Upgrade Demo Auto-Play audio engine (`src/audio/synth.rs`) to pure-Rust `rustysynth` SoundFont 2 stereo playback with Yamaha Disklavier Pro Acoustic Grand Piano (`YDP-GrandPiano.sf2`, auto-cached) + system SF2 + fallback synth
- [x] Upgrade PulseAudio & cpal Demo output streams to true stereo (`FrontLeft`/`FrontRight`) with MIDI sustain pedal (CC 64) and reverb support
- [x] Implement ByteDance High-Resolution Piano Transcription ONNX engine (`src/transcription/piano_onnx.rs`) using existing `ort` dependency: auto-download/cache, 16 kHz resampling, 10s 50%-overlap enframe/deframe, Kong et al. `RegressionPostProcessor` (notes + sustain pedals), and silence-RMS room-noise gate
- [x] Connect `spawn_full_analysis` to HTDemucs AI Piano Isolation -> High-Res Piano AI ONNX (falling back gracefully to tuned Basic Pitch + Goertzel refinement if offline before cache)
- [x] Display active sampled piano engine label in bottom bar during Demo playback and verify zero compiler warnings + passing tests

## Completed: Phase 10 — UI Stability & AI Piano Isolation
- [x] Fix bottom bar button shifting by placing transport controls in a fixed-left container and giving Target/Playing & Score fixed-width truncated layouts (`src/ui/status.rs`)
- [x] Integrate HTDemucs AI stem separation (`stem-splitter-core`, `Stem::Other`) in `src/transcription/isolate.rs` with smooth monotonic progress reporting and automatic offline DSP fallback
- [x] Add `AI Piano Isolation` toggle (enabled by default) in the top bar
- [x] Implement piano note refinement pipeline (`src/transcription/refine.rs`): pitch-bend stability filter, harmonic overtone ghost suppression (+12/+19/+24), adaptive velocity floor, micro-stutter merge, and 5-note chord polyphony cap
- [x] Verify live HTDemucs ONNX model download/caching and CPU stem separation end-to-end
- [x] Verify all 45 unit/integration tests pass with zero compiler warnings

## Post-MVP Backlog (Future)
- [ ] Optional transcription JSON cache on disk (`serde_json`) to skip re-analyzing previously loaded songs
- [ ] Configurable look-ahead speed slider and optional Timed vs Wait-for-Note toggle in Game Mode
- [ ] Interactive microphone gain / RMS threshold calibration slider
- [ ] Polyphonic microphone pitch detection
