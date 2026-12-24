# TODO

## Completed: Phase 6 — Comparison Engine
- [x] Implement `NoteComparator` in `src/engine/comparator.rs`
- [x] Group simultaneous transcribed notes (within 50ms) into single-note or chord `PracticeStep`s
- [x] Implement pitch matching (exact MIDI default, configurable ±1 semitone) and ±150ms timing window check
- [x] Track per-note status (`Pending`, `Hit`, `Missed`, `WrongPitch`) and running score
- [x] Implement wait-for-user progression with post-hit ringing cooldown, wrong-pitch debounce, `skip()`, and `reset()`
- [x] Add comprehensive unit tests for single notes, chords, tolerance window, cooldown, skip, and reset

## Current Sprint: Phase 7 — Integration
- [ ] Wire `NoteComparator`, `MicSession`, and real-time visual feedback (green/red 300ms key flashes, last detected note, score, chord target highlights) into `src/app.rs`
- [ ] Deactivate microphone cleanly when practice stops, completes, or a new audio file is loaded
- [ ] Show clear non-crashing error state if microphone is unavailable
- [ ] Add end-to-end integration test (synthesize multi-note song WAV/FLAC -> `load_audio` -> `transcribe_audio_with_progress` -> `NoteComparator` + `RealtimePitchDetector` simulated playing)
- [ ] Test with a generated real-length piano melody audio file (WAV/MP3/FLAC) and measure transcription speed in release mode
- [ ] Clean up any compiler warnings and update `KNOWN_ISSUES.md`, `PROGRESS.md`, `TODO.md`
