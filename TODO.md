# TODO

## Completed: Phase 3 — Transcription
- [x] Integrate `basic-pitch-rs` (`basic_pitch`) in `src/transcription/basic_pitch.rs`
- [x] Resample loaded mono PCM audio to 22,050 Hz (Hann-windowed sinc, gain-preserving)
- [x] Run transcription on a background thread with real window-level progress reporting (`0.0..=1.0`)
- [x] Convert `basic_pitch::NoteEvent` to app `NoteEvent`
- [x] Filter notes to piano range (MIDI 21–108) and sort by `start_time_ms` ascending
- [x] Add unit tests for resampling, filtering/sorting, and real A4 sine wave transcription

## Current Sprint: Phase 4 — Piano UI
- [ ] Implement 88-key virtual piano keyboard (A0–C8) in `src/ui/piano.rs` with accurate white/black key geometry
- [ ] Support target highlights (blue), correct flash (green, 300ms), and wrong-pitch flash (red, 300ms), including simultaneous chords
- [ ] Implement top bar (Load Audio File via `rfd`, file name & duration, transcription progress bar) and bottom status bar (target note name, score, last detected note, Start/Stop Practice, Skip, Restart) in `src/ui/status.rs`
- [ ] Wire Phase 4 UI into `src/app.rs` (loading + transcribing + visual piano display)
- [ ] Add unit tests for keyboard layout geometry and flash expiration logic
