# TODO

## Completed: Phase 2 — Audio Loading
- [x] Implement `audio/loader.rs` with `load_audio(path) -> Result<AudioData>`
- [x] Handle WAV (16-bit PCM and other PCM formats) via `symphonia`
- [x] Handle MP3 via `symphonia`
- [x] Handle FLAC via `symphonia`
- [x] Downmix stereo/multichannel audio to mono `f32`
- [x] Write unit tests: load generated WAV, MP3, and FLAC sine waves + stereo downmix

## Current Sprint: Phase 3 — Transcription
- [ ] Integrate `basic-pitch-rs` (`basic_pitch`) in `src/transcription/basic_pitch.rs`
- [ ] Resample loaded mono PCM audio to 22,050 Hz (Basic Pitch required sample rate) without normalizing gain
- [ ] Run transcription on a background thread with real window-level progress reporting (0.0..=1.0)
- [ ] Convert `basic_pitch::NoteEvent` to app `NoteEvent` (`pitch`, `start_time_ms`, `end_time_ms`, `velocity`)
- [ ] Filter notes to piano range (MIDI 21–108) and sort by `start_time_ms` ascending (then `pitch`)
- [ ] Add unit tests for resampling, filtering/sorting, and end-to-end sine wave transcription
