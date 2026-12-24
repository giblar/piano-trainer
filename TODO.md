# TODO

## Completed: Phase 5 — Microphone + Pitch Detection
- [x] Implement real-time monophonic pitch detector (`McLeodDetector`) in `src/pitch/detector.rs`
- [x] Emit `DetectedNote { pitch, timestamp_ms, confidence }` with 0.7 confidence threshold and piano-range filtering (21–108)
- [x] Implement low-latency microphone capture in `src/audio/mic.rs` (pure-Rust native PulseAudio/PipeWire-Pulse client on Linux + `cpal` on non-Linux / `--features cpal-alsa`) with dedicated pitch-detection worker thread
- [x] Gracefully handle missing/unavailable microphone without crashing
- [x] Add unit tests for pitch detection and microphone session lifecycle

## Current Sprint: Phase 6 — Comparison Engine
- [ ] Implement `NoteComparator` in `src/engine/comparator.rs`
- [ ] Group simultaneous transcribed notes (within onset window) into practice steps (single notes & chords)
- [ ] Implement pitch matching (exact MIDI default, configurable `±1` semitone) and timing tolerance window (`±150ms`)
- [ ] Track per-note status (`Pending`, `Hit`, `Missed`, `WrongPitch`) and running score (`hits / total`)
- [ ] Implement wait-for-user progression: highlight all chord keys, require highest note to hit & advance, plus `skip()` and `reset()`
- [ ] Debounce repeated identical wrong-pitch detections so continuous mic frames don't spam wrong feedback
- [ ] Write thorough unit tests for single notes, chords, tolerance window, skip, restart, and pitch tolerance
