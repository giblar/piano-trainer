# TODO

## Completed: Phase 8 — UI Polish
- [x] Add dark palette & theme module (`src/ui/theme.rs`) and bundle Inter + JetBrains Mono (`assets/fonts/`)
- [x] Build time-based animation helpers (`src/ui/anim.rs`: `shake_offset_x`, `flash_intensity`, `pop_scale`, `lerp_color`, `PianoAnimState`)
- [x] Overhaul 88-key piano keyboard (`src/ui/piano.rs`) with realistic shadows, 60% black keys, smooth 150ms highlight transitions, pressed state, glow + `✓ +1` popup, shake, and missed flash
- [x] Overhaul top bar & bottom bar (`src/ui/status.rs`) with generous spacing, rounded frames, large target readout, animated score pop, and proper transcription progress bar
- [x] Verify `cargo build` and `cargo test` (30 tests passing, zero warnings)

## Current Sprint: Phase 9 — Falling Notes Game Mode
- [ ] Extract shared pitch-matching & timing-window helpers in `src/engine/comparator.rs` and implement pure `GameEngine` state machine (no egui dependency)
- [ ] Add `AppMode` (`Practice` vs `Game`) toggle in top bar (`src/ui/status.rs`)
- [ ] Implement `src/ui/highway.rs` (60% highway / 40% keyboard split, subtle hit line, key-aligned semi-transparent rounded blocks, active glow, hit sparkle/shrink, wrong shake, missed fade-out)
- [ ] Wire Game Mode clock, lead-in countdown, mic evaluation loop, and end-of-game Results overlay (score, accuracy %, Play Again) in `src/app.rs`
- [ ] Add unit tests for highway timing math (`block_vertical_bounds`) and pure game hit/wrong/miss decision logic
- [ ] Update `PROGRESS.md`, `TODO.md`, `DECISIONS.md`, and `KNOWN_ISSUES.md`
