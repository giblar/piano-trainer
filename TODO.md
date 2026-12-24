# TODO

## Completed: Phase 7 — Integration (MVP Complete)
- [x] Wire `NoteComparator`, `MicSession`, and real-time visual feedback (green/red 300ms key flashes, last detected note, score, chord highlights, `±1 semitone` toggle) into `src/app.rs`
- [x] Cleanly deactivate microphone on Stop Practice, song completion, or loading a new audio file
- [x] Show non-crashing error state if microphone is unavailable
- [x] Add end-to-end integration test (`load_audio` FLAC/WAV -> `transcribe_audio_with_progress` -> `RealtimePitchDetector` -> `NoteComparator`)
- [x] Run release build & 3-minute song transcription benchmark (completed in 4.29s, well under 30s target)
- [x] Resolve all compiler warnings (`cargo build` and `cargo test` clean)
- [x] Update `KNOWN_ISSUES.md`, `PROGRESS.md`, and `TODO.md`

## Post-MVP Backlog (Future)
- [ ] Auto-advance timed practice mode using `NoteComparator::process_detected_timed`
- [ ] Optional transcription JSON cache on disk (`serde_json`) to skip re-transcribing the same audio file
- [ ] Interactive microphone gain / RMS threshold calibration slider
- [ ] Polyphonic microphone pitch detection
