# Progress

## Phase 1: Project Setup
- [x] Cargo project initialized
- [x] Dependencies added to Cargo.toml
- [x] Module structure created
- [x] Progress tracking files created

## Phase 2: Audio Loading
- [ ] WAV loader implemented
- [ ] MP3 loader implemented
- [ ] FLAC loader implemented
- [ ] Stereo-to-mono downmix
- [ ] Unit tests for loader

## Phase 3: Transcription
- [ ] basic-pitch-rs (or CLI wrapper) integrated
- [ ] Transcription runs on background thread
- [ ] Output converted to Vec<NoteEvent>
- [ ] Notes filtered to piano range and sorted

## Phase 4: Piano UI
- [ ] 88-key keyboard rendered with correct layout
- [ ] Key highlighting logic (target / correct / wrong)
- [ ] Status bar with target note and score

## Phase 5: Microphone + Pitch Detection
- [ ] Audio input capture working (PulseAudio on Linux / cpal)
- [ ] Monophonic pitch detector implemented
- [ ] DetectedNote events emitted with confidence threshold

## Phase 6: Comparison Engine
- [ ] Note matching logic with tolerance window
- [ ] Score tracking
- [ ] Wait-for-user advance logic

## Phase 7: Integration
- [ ] End-to-end flow works: load -> transcribe -> practice
- [ ] Manual test with a real song
- [ ] KNOWN_ISSUES.md updated with findings
