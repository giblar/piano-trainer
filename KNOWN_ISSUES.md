# Known Issues

- [ ] Transcription accuracy may degrade on full-band pop songs (vocals/drums interfere).
- [ ] Microphone latency varies by device; may need calibration.
- [ ] On Linux, `cpal`'s ALSA backend requires `libasound2-dev` (`alsa.pc`) to compile; the default Linux build therefore uses pure-Rust native PulseAudio protocol (`pulseaudio` crate) which works with both PulseAudio and PipeWire-Pulse. Systems using pure ALSA without PulseAudio/PipeWire should install `libasound2-dev` and build with `--features cpal-alsa`.
