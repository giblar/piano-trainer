# TODO

## Completed: Phase 9 — Falling Notes Game Mode
- [x] Extract shared comparison helpers (`pitch_matches`, `is_within_timing_window`, `is_past_miss_window`, `is_in_cooldown`) in `src/engine/comparator.rs`
- [x] Implement pure `GameEngine` state machine (`src/engine/game.rs`) with 2000ms lead-in, ±150ms hit window, wrong-pitch wait-until-timeout recovery, miss expiration, accuracy %, and reset
- [x] Add `AppMode` (`Practice` vs `Game`) segmented toggle in top bar (`src/ui/status.rs`)
- [x] Implement falling notes highway (`src/ui/highway.rs`) with 60/40 vertical split, pixel-exact piano key alignment, 3000ms look-ahead, duration-scaled rounded blocks, hand color scheme, active glow, hit shrink + sparkle ring, wrong red shake, missed fade-out, and end-of-game Results card
- [x] Wire Game Mode clock, mic event loop, Play Again, and mode switching in `src/app.rs`
- [x] Add unit tests for highway timing math and game hit/wrong/miss decision logic (36 total tests passing, zero warnings)

## Post-MVP Backlog (Future)
- [ ] Configurable look-ahead speed slider (e.g. 1500ms–5000ms) and tempo scaling in Game Mode
- [ ] Optional transcription JSON cache on disk (`serde_json`) to skip re-transcribing the same audio file
- [ ] Interactive microphone gain / RMS threshold calibration slider
- [ ] Polyphonic microphone pitch detection
