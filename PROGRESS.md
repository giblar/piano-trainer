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
- [ ] Note matching logic with tolerance window
- [ ] Score tracking
- [ ] Wait-for-user advance logic

## Phase 7: Integration
- [ ] End-to-end flow works: load -> transcribe -> practice
- [ ] Manual test with a real song
- [ ] KNOWN_ISSUES.md updated with findings
