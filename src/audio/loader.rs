//! Audio file loader (WAV, MP3, FLAC -> mono f32 PCM).
//! Implemented in Phase 2.

use std::path::Path;

use anyhow::Result;

use crate::types::AudioData;

#[allow(dead_code)]
pub fn load_audio(_path: &Path) -> Result<AudioData> {
    anyhow::bail!("audio loader not yet implemented (Phase 2)")
}
