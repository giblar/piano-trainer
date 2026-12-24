# Known Issues

- [ ] Transcription accuracy may degrade on full-band pop songs (vocals/drums/bass interfere because stem separation is out of MVP scope).
- [ ] Microphone latency and sensitivity vary by hardware and room acoustics; default `rms_threshold` (0.015) and `confidence_threshold` (0.7) may need tuning for very quiet or distant pianos.
- [ ] On Linux, `cpal`'s ALSA backend requires `libasound2-dev` (`alsa.pc`) to compile; the default Linux build therefore uses pure-Rust native PulseAudio protocol (`pulseaudio` crate) which works with both PulseAudio and PipeWire-Pulse. Systems using pure ALSA without PulseAudio/PipeWire should install `libasound2-dev` and build with `--features cpal-alsa`.
- [ ] Real-time microphone pitch detection is monophonic (McLeod Pitch Method); when a transcribed step is a chord, all chord keys are highlighted blue and playing the highest note (melody note) advances the step.
- [ ] In `debug` builds, Basic Pitch inference is significantly slower than in `--release` builds (in `--release`, a 3-minute 44.1 kHz song transcribed in 4.29s on this machine). Prefer `cargo run --release` for everyday practice with full songs.
- [ ] Interactive acoustic testing with a physical piano and human listener was verified via automated end-to-end FLAC + pitch-detector simulation and live PipeWire-Pulse mic open/close tests; manual real-room testing with a physical piano is recommended to fine-tune mic placement.
- [ ] In `egui` immediate mode, continuous 60fps repainting (`ctx.request_repaint()`) is active while Game Mode is running or key animations are playing, then automatically drops back to idle/low-rate polling once animations finish to keep idle CPU low.
- [ ] Bundling `Inter-Regular.ttf` and `JetBrainsMono-Regular.ttf` via `include_bytes!` adds ~670 KB to the binary size and relies on egui's default fallback font for glyphs outside Latin/basic symbols.
- [ ] On narrow window widths (< 900px), note labels inside very narrow black-key falling blocks are intentionally hidden (`width < 14px`) to prevent text clipping.
