//! Audio file loader supporting WAV, MP3, and FLAC decoded into mono `f32` PCM.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use thiserror::Error;

use crate::types::AudioData;

/// Decoded stereo `f32` PCM audio (mono files are duplicated cleanly to both channels).
#[derive(Debug, Clone)]
pub struct StereoAudioData {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub sample_rate: u32,
}

/// Supported audio file extensions (lowercase).
pub const SUPPORTED_EXTENSIONS: &[&str] = &["wav", "mp3", "flac"];

#[derive(Debug, Error)]
pub enum AudioLoadError {
    #[error("failed to open audio file '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("unsupported audio format '{ext}' (supported: wav, mp3, flac)")]
    UnsupportedFormat { ext: String },
    #[error("failed to probe audio container: {0}")]
    Probe(String),
    #[error("no decodable audio track found in file")]
    NoAudioTrack,
    #[error("missing sample rate or channel metadata in audio track")]
    MissingTrackMetadata,
    #[error("failed to initialize audio decoder: {0}")]
    DecoderInit(String),
    #[error("error while decoding audio stream: {0}")]
    Decode(String),
    #[error("audio file contains no decodable samples")]
    EmptyAudio,
}

/// Returns true if the path's extension is one of WAV, MP3, or FLAC (case-insensitive).
pub fn is_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            SUPPORTED_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

/// Downmix interleaved multi-channel `f32` PCM samples to mono by averaging channels per frame.
pub fn downmix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels == 0 || interleaved.is_empty() {
        return Vec::new();
    }
    if channels == 1 {
        return interleaved.to_vec();
    }

    let inv = 1.0 / channels as f32;
    let frame_count = interleaved.len() / channels;
    let mut mono = Vec::with_capacity(frame_count);
    for frame in interleaved.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum * inv);
    }
    mono
}

/// Load a local WAV, MP3, or FLAC audio file and decode it to mono `f32` PCM.
pub fn load_audio(path: &Path) -> Result<AudioData, AudioLoadError> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if !is_supported_extension(path) {
            return Err(AudioLoadError::UnsupportedFormat {
                ext: ext.to_string(),
            });
        }
    }

    let file = File::open(path).map_err(|source| AudioLoadError::Io {
        path: path.display().to_string(),
        source,
    })?;

    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(&ext.to_ascii_lowercase());
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| AudioLoadError::Probe(e.to_string()))?;

    let mut format = probed.format;

    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or(AudioLoadError::NoAudioTrack)?;

    let track_id = track.id;
    let mut sample_rate = track.codec_params.sample_rate;
    let mut channels = track.codec_params.channels.map(|c| c.count());

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| AudioLoadError::DecoderInit(e.to_string()))?;

    let mut mono_samples: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => return Err(AudioLoadError::Decode(err.to_string())),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(buf) => buf,
            Err(SymphoniaError::DecodeError(_)) => {
                // Skip recoverable corrupted frames (common at MP3 boundaries).
                continue;
            }
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => return Err(AudioLoadError::Decode(err.to_string())),
        };

        let spec = *decoded.spec();
        if sample_rate.is_none() {
            sample_rate = Some(spec.rate);
        }
        let ch = spec.channels.count();
        if channels.is_none() {
            channels = Some(ch);
        }

        let buf = sample_buf.get_or_insert_with(|| {
            SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
        });
        // Reallocate if a later packet has larger capacity or different spec.
        if buf.capacity() < decoded.frames() * ch {
            *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        }

        buf.copy_interleaved_ref(decoded);
        let interleaved = buf.samples();
        if ch <= 1 {
            mono_samples.extend_from_slice(interleaved);
        } else {
            mono_samples.extend(downmix_to_mono(interleaved, ch));
        }
    }

    let sample_rate = sample_rate.ok_or(AudioLoadError::MissingTrackMetadata)?;
    let _channels = channels.ok_or(AudioLoadError::MissingTrackMetadata)?;

    if mono_samples.is_empty() {
        return Err(AudioLoadError::EmptyAudio);
    }

    let duration_secs = mono_samples.len() as f32 / sample_rate as f32;
    Ok(AudioData {
        samples: mono_samples,
        sample_rate,
        duration_secs,
    })
}

/// Load a local WAV, MP3, or FLAC audio file preserving stereo L/R channels
/// (required by stereo stem-separation networks such as HTDemucs 6-stem).
pub fn load_audio_stereo(path: &Path) -> Result<StereoAudioData, AudioLoadError> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if !is_supported_extension(path) {
            return Err(AudioLoadError::UnsupportedFormat {
                ext: ext.to_string(),
            });
        }
    }

    let file = File::open(path).map_err(|source| AudioLoadError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(&ext.to_ascii_lowercase());
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| AudioLoadError::Probe(e.to_string()))?;
    let mut format = probed.format;

    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or(AudioLoadError::NoAudioTrack)?;

    let track_id = track.id;
    let mut sample_rate = track.codec_params.sample_rate;
    let mut channels = track.codec_params.channels.map(|c| c.count());

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| AudioLoadError::DecoderInit(e.to_string()))?;

    let mut left: Vec<f32> = Vec::new();
    let mut right: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => return Err(AudioLoadError::Decode(err.to_string())),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(buf) => buf,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => return Err(AudioLoadError::Decode(err.to_string())),
        };

        let spec = *decoded.spec();
        if sample_rate.is_none() {
            sample_rate = Some(spec.rate);
        }
        let ch = spec.channels.count().max(1);
        if channels.is_none() {
            channels = Some(ch);
        }

        let buf = sample_buf
            .get_or_insert_with(|| SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
        if buf.capacity() < decoded.frames() * ch {
            *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        }

        buf.copy_interleaved_ref(decoded);
        let interleaved = buf.samples();
        if ch == 1 {
            left.extend_from_slice(interleaved);
            right.extend_from_slice(interleaved);
        } else {
            for frame in interleaved.chunks_exact(ch) {
                left.push(frame[0]);
                right.push(frame[1]);
            }
        }
    }

    let sample_rate = sample_rate.ok_or(AudioLoadError::MissingTrackMetadata)?;
    let _channels = channels.ok_or(AudioLoadError::MissingTrackMetadata)?;
    if left.is_empty() {
        return Err(AudioLoadError::EmptyAudio);
    }

    Ok(StereoAudioData {
        left,
        right,
        sample_rate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::Command;

    /// Build a minimal valid 16-bit PCM WAV file in memory.
    fn build_pcm16_wav(sample_rate: u32, channels: u16, samples_interleaved: &[i16]) -> Vec<u8> {
        let bits_per_sample: u16 = 16;
        let byte_rate = sample_rate * channels as u32 * (bits_per_sample as u32 / 8);
        let block_align = channels * (bits_per_sample / 8);
        let data_size = (samples_interleaved.len() * 2) as u32;
        let riff_size = 36 + data_size;

        let mut bytes = Vec::with_capacity((44 + data_size) as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&riff_size.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");

        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM format
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&byte_rate.to_le_bytes());
        bytes.extend_from_slice(&block_align.to_le_bytes());
        bytes.extend_from_slice(&bits_per_sample.to_le_bytes());

        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        for &s in samples_interleaved {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        bytes
    }

    fn temp_file_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "piano_trainer_test_{}_{}",
            std::process::id(),
            name
        ))
    }

    #[test]
    fn downmix_to_mono_averages_channels() {
        assert_eq!(downmix_to_mono(&[0.2, 0.4], 1), vec![0.2, 0.4]);
        let stereo = downmix_to_mono(&[0.8, 0.2, -0.4, 0.4], 2);
        assert_eq!(stereo.len(), 2);
        assert!((stereo[0] - 0.5).abs() < 1e-6);
        assert!((stereo[1] - 0.0).abs() < 1e-6);
        assert!(downmix_to_mono(&[], 2).is_empty());
        assert!(downmix_to_mono(&[1.0, 2.0], 0).is_empty());
    }

    #[test]
    fn supported_extensions_check() {
        assert!(is_supported_extension(Path::new("song.wav")));
        assert!(is_supported_extension(Path::new("song.MP3")));
        assert!(is_supported_extension(Path::new("song.Flac")));
        assert!(!is_supported_extension(Path::new("song.ogg")));
        assert!(!is_supported_extension(Path::new("song.txt")));
    }

    #[test]
    fn load_mono_sine_wav() {
        let sr = 44_100u32;
        let n_samples = sr as usize; // 1.0 second
        let pcm: Vec<i16> = (0..n_samples)
            .map(|i| {
                let t = i as f32 / sr as f32;
                let s = 0.5 * (TAU * 440.0 * t).sin();
                (s * i16::MAX as f32) as i16
            })
            .collect();

        let path = temp_file_path("mono_sine.wav");
        let wav = build_pcm16_wav(sr, 1, &pcm);
        File::create(&path).unwrap().write_all(&wav).unwrap();

        let audio = load_audio(&path).expect("should load mono WAV");
        let _ = std::fs::remove_file(&path);

        assert_eq!(audio.sample_rate, sr);
        assert_eq!(audio.samples.len(), n_samples);
        assert!((audio.duration_secs - 1.0).abs() < 1e-3);
        let peak = audio
            .samples
            .iter()
            .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
        assert!((peak - 0.5).abs() < 0.01);
    }

    #[test]
    fn load_stereo_wav_downmixes_to_mono() {
        let sr = 22_050u32;
        let frames = 2205usize; // 0.1s
        let mut pcm = Vec::with_capacity(frames * 2);
        for _ in 0..frames {
            // Left = +0.5, Right = +0.1 -> mono average = +0.3
            pcm.push((0.5 * i16::MAX as f32) as i16);
            pcm.push((0.1 * i16::MAX as f32) as i16);
        }

        let path = temp_file_path("stereo.wav");
        let wav = build_pcm16_wav(sr, 2, &pcm);
        File::create(&path).unwrap().write_all(&wav).unwrap();

        let audio = load_audio(&path).expect("should load stereo WAV");
        let _ = std::fs::remove_file(&path);

        assert_eq!(audio.sample_rate, sr);
        assert_eq!(audio.samples.len(), frames);
        let avg: f32 = audio.samples.iter().sum::<f32>() / audio.samples.len() as f32;
        assert!((avg - 0.3).abs() < 0.01);
    }

    #[test]
    fn rejects_unsupported_extension() {
        let path = temp_file_path("not_audio.txt");
        let err = load_audio(&path).unwrap_err();
        assert!(matches!(err, AudioLoadError::UnsupportedFormat { .. }));
    }

    #[test]
    fn load_mp3_and_flac_when_ffmpeg_available() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }

        let sr = 44_100u32;
        let frames = sr as usize / 2; // 0.5s
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let sample = (0.4 * (TAU * 440.0 * t).sin() * i16::MAX as f32) as i16;
            pcm.push(sample);
            pcm.push(sample);
        }

        let wav_path = temp_file_path("src_for_transcode.wav");
        let mp3_path = temp_file_path("test_sine.mp3");
        let flac_path = temp_file_path("test_sine.flac");
        File::create(&wav_path)
            .unwrap()
            .write_all(&build_pcm16_wav(sr, 2, &pcm))
            .unwrap();

        let mp3_status = Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-i",
                wav_path.to_str().unwrap(),
                mp3_path.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(mp3_status.success());

        let flac_status = Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-i",
                wav_path.to_str().unwrap(),
                flac_path.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(flac_status.success());

        let mp3_audio = load_audio(&mp3_path).expect("should decode MP3");
        assert_eq!(mp3_audio.sample_rate, sr);
        assert!(mp3_audio.duration_secs > 0.45 && mp3_audio.duration_secs < 0.65);

        let flac_audio = load_audio(&flac_path).expect("should decode FLAC");
        assert_eq!(flac_audio.sample_rate, sr);
        assert_eq!(flac_audio.samples.len(), frames);
        assert!((flac_audio.duration_secs - 0.5).abs() < 1e-3);

        let _ = std::fs::remove_file(&wav_path);
        let _ = std::fs::remove_file(&mp3_path);
        let _ = std::fs::remove_file(&flac_path);
    }
}
