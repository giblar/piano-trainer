# TODO

## Completed: Phase 12 — Sheet-Music-Calibrated Accuracy Polish & Timeline Seek Bar
- [x] Extend 4-stem HTDemucs (`src/transcription/isolate.rs`) to extract both `Stem::Other` and `Stem::Vocals` in one forward pass with matched gain scaling
- [x] Implement `merge_mask_pump_stutters` & `filter_vocal_bleed` in `src/transcription/piano_onnx.rs` calibrated against *When I Was Your Man* sheet music & *Harum Manis*
- [x] Implement `SongSynth::seek_ms` / `DemoPlaybackSession::seek_ms` (full voice + reverb buffer flush & sustain pedal state sync), `GameEngine::seek_to_ms`, and `NoteComparator::seek_to_ms`
- [x] Implement interactive scrubbable timeline seek bar (horizontal track + piano-activity ticks + draggable circular thumb + hover timestamp) in `src/ui/status.rs` & wire into `src/app.rs`
- [x] Add Demo output volume slider + mute toggle and live microphone input level meter (`src/audio/synth.rs`, `src/audio/mic.rs`, `src/ui/status.rs`)
- [x] Upgrade `src/transcription/piano_onnx.rs` to 6-stage `DecodedPianoNote` neural+acoustic ghost elimination (`onset_peak`, `early_frame_mean`, chord-aware vocal bleed, stutter merge, harmonic de-ghosting, isolated micro-ghost cleanup) and ear-verify both complete 3.5-minute FLAC songs end-to-end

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
