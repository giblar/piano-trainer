# TODO

## Completed: Phase 9 — Falling Notes Game Mode + Demo Auto-Play & Wait-for-Note Pausing
- [x] Extract shared comparison helpers (`pitch_matches`, `is_within_timing_window`, `is_past_miss_window`, `is_in_cooldown`) in `src/engine/comparator.rs`
- [x] Implement pure `GameEngine` (`src/engine/game.rs`) with Wait-for-Note pausing (blocks stop on the hit line until matching mic input or Skip), monotonic visual animation clock, Demo sync, and accuracy/results tracking
- [x] Implement pure-Rust polyphonic piano synthesizer & audio playback stream (`src/audio/synth.rs`) for Demo Auto-Play via PulseAudio/PipeWire-Pulse (Linux default) and `cpal` (Windows/macOS / `--features cpal-alsa`)
- [x] Add `Play Demo` / `Stop Demo` and `Skip` controls in Game Mode bottom bar (`src/ui/status.rs`) and `Play <Note> to continue` / `AUTO-PLAY DEMO` HUD indicators in `src/ui/highway.rs`
- [x] Verify 40/40 unit & integration tests passing with zero warnings

## Post-MVP Backlog (Future)
- [ ] Configurable look-ahead speed slider and optional Timed vs Wait-for-Note toggle in Game Mode
- [ ] Optional transcription JSON cache on disk (`serde_json`) to skip re-transcribing the same audio file
- [ ] Interactive microphone gain / RMS threshold calibration slider
- [ ] Polyphonic microphone pitch detection
