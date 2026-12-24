# Decisions

## 2026-12-25: Use `basic-pitch-rs` v0.2 for transcription
- Reason: Pure Rust port of Spotify Basic Pitch (`basic-pitch-rs = "0.2"`, library name `basic_pitch`), available on crates.io with `tract` + `bundled-model` features. Embeds `nmp.onnx` (~230 KB), requires no Python or external ONNX Runtime, and works completely offline.
- Trade-off: `tract` is somewhat slower than ONNX Runtime on CPU, but supports multi-threading via `BasicPitch::with_threads` and easily meets offline desktop needs.
- Detail: Expects mono `f32` audio at 22,050 Hz without gain normalization.

## 2026-12-25: Support FLAC in addition to WAV and MP3
- Reason: User requested FLAC support alongside WAV and MP3.
- Implementation: Enable `symphonia` features `["mp3", "wav", "pcm", "flac"]` and include `.flac` in the file picker filter.

## 2026-12-25: Use `pitch-detection` crate (`McLeodDetector`) for real-time mic pitch detection
- Reason: `yinfft` is not published on crates.io. `pitch-detection` v0.3 provides pure-Rust FFT-accelerated McLeod Pitch Method (`McLeodDetector`) and YIN (`YINDetector`) with configurable power and clarity (confidence) thresholds (default clarity 0.7) at arbitrary sample rates.
- Trade-off: Monophonic only (matching MVP scope); polyphonic mic detection remains out of scope for MVP.

## 2026-12-25: Pure-Rust `pulseaudio` backend by default on Linux; `cpal` on non-Linux and via optional `cpal-alsa` feature
- Reason: `cpal` on Linux unconditionally depends on `alsa-sys`, which requires system `libasound2-dev` (`alsa.pc`) headers that are not installed on this development machine. Meanwhile, the host runs PipeWire with PulseAudio compatibility (`/run/user/$UID/pulse/native`).
- Implementation: Use the pure-Rust `pulseaudio` v0.3 crate (the same native protocol crate used internally by `cpal` v0.18's PulseAudio host) by default on Linux so builds succeed offline with zero extra C dev packages. Keep `cpal` as the default backend on Windows/macOS and opt-in on Linux via `--features cpal-alsa`.

## 2026-12-25: MVP Practice Defaults (from PRD Section 9)
- Pitch tolerance: exact MIDI match by default (configurable to ±1 semitone in `ComparatorConfig`).
- Progression mode: wait-for-user mode with a "Skip" button and "Restart" button.
- Chords in target notes: group simultaneous target notes (within onset window), highlight all keys in the chord on the keyboard, and require the highest note (melody note) to be played to advance (consistent with monophonic mic input).

## 2026-12-25: Phase 8 Dark Palette & Bundled Typography
- Palette: Tokyo Night / Catppuccin-inspired dark theme (`#1e1e2e` background, `#282a36` panels, `#313444` interactive surfaces, `#7aa2f7` target accent, `#9ece6a` hit success, `#f7768e` wrong error, `#e0af68` missed amber, `#c0caf5` primary text).
- Fonts: Embedded `Inter-Regular.ttf` (Proportional) and `JetBrainsMono-Regular.ttf` (Monospace for note names, timestamps, and score) via `include_bytes!` while keeping egui's default fonts as fallbacks for symbol coverage.
- Animations: All key transitions (~150ms fade), flashes (~320ms), wrong-hit shakes (~200ms damped sine), score pops, and floating `✓ +1` popups are driven by `ctx.input(|i| i.time)` so animations are strictly framerate-independent.
