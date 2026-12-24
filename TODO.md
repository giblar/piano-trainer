# TODO

## Completed: Phase 1 — Project Setup
- [x] Verify Cargo project and dependencies (`eframe`, `egui`, `rfd`, `symphonia` with WAV/MP3/FLAC, `basic-pitch-rs`, `pitch-detection`, `pulseaudio`/`cpal`)
- [x] Create module structure (`types`, `app`, `audio`, `transcription`, `pitch`, `engine`, `ui`)
- [x] Create tracking files (`PROGRESS.md`, `TODO.md`, `DECISIONS.md`, `KNOWN_ISSUES.md`)

## Current Sprint: Phase 2 — Audio Loading
- [ ] Implement `audio/loader.rs` with `load_audio(path) -> Result<AudioData>`
- [ ] Handle WAV (16-bit PCM and other PCM formats) via `symphonia`
- [ ] Handle MP3 via `symphonia`
- [ ] Handle FLAC via `symphonia`
- [ ] Downmix stereo/multichannel audio to mono `f32`
- [ ] Write unit tests: load generated WAV, MP3, and FLAC sine waves + stereo downmix
