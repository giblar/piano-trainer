# TODO

## Completed: Phase 4 — Piano UI
- [x] Implement 88-key virtual piano keyboard (A0–C8) in `src/ui/piano.rs` with accurate white/black key geometry
- [x] Support target highlights (blue), correct flash (green, 300ms), and wrong-pitch flash (red, 300ms), including simultaneous chords
- [x] Implement top bar (Load Audio File via `rfd`, WAV/MP3/FLAC filter, file name & duration, transcription progress bar) and bottom status bar in `src/ui/status.rs`
- [x] Wire Load -> Transcribe -> Display keyboard flow into `src/app.rs`
- [x] Add unit tests for keyboard geometry, flash expiration, and status formatting

## Current Sprint: Phase 5 — Microphone + Pitch Detection
- [ ] Implement real-time monophonic pitch detector (`McLeodDetector` from `pitch-detection`) in `src/pitch/detector.rs`
- [ ] Emit `DetectedNote { pitch, timestamp_ms, confidence }` with configurable confidence threshold (default 0.7) and piano range filtering (MIDI 21–108)
- [ ] Implement low-latency microphone capture in `src/audio/mic.rs` (pure-Rust native PulseAudio/PipeWire protocol on Linux + `cpal` on non-Linux / `--features cpal-alsa`)
- [ ] Gracefully handle missing/unavailable microphone without crashing (return clear error)
- [ ] Add unit tests for pitch detector (C4, A4, E3, silence/noise rejection, streaming chunk accumulation)
