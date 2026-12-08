//! utils/mod.rs
//! purpose: Public API of the utils module.
//! Ported from: src/utils/exports.ts
//!
//! TypeScript's `exports.ts` maps to `mod.rs` in Rust.
//! Types/constants are defined here; re-exports expose sub-module items.
//!
//! Note: `SpessaSynthCoreUtils` (a JS-only utility aggregate object) is not ported.

pub mod audio_files;
pub mod byte_functions;
pub mod date;
pub mod fill_with_defaults;
pub mod indexed_array;
pub mod loggin;
pub mod midi_hacks;
pub mod other;
pub mod riff_chunk;

// --- Re-exports (equivalent to the `export { ... } from "..."` lines in exports.ts) ---

pub use audio_files::audio_files::audio_to_wav;
pub use indexed_array::IndexedByteArray;
pub use riff_chunk::FourCC;

// --- Types and constants from exports.ts ---

/// WAV metadata fields embedded into the INFO LIST chunk.
/// Equivalent to: `interface WaveMetadata` in exports.ts
#[derive(Debug, Clone, Default)]
pub struct WaveMetadata {
    /// Song title (INAM chunk).
    pub title: Option<String>,
    /// Artist name (IART chunk).
    pub artist: Option<String>,
    /// Album name (IPRD chunk).
    pub album: Option<String>,
    /// Genre (IGNR chunk).
    pub genre: Option<String>,
}

/// Options for WAV file writing.
/// Equivalent to: `interface WaveWriteOptions` in exports.ts
#[derive(Debug, Clone)]
pub struct WaveWriteOptions {
    /// Normalize audio to prevent clipping. Recommended.
    /// Equivalent to: `normalizeAudio: boolean`
    pub normalize_audio: bool,
    /// The loop start and end (exclusive) in sample points. A CUE chunk is written if both are set.
    /// Equivalent to: `loopStart?: number; loopEnd?: number`
    pub loop_start: Option<u32>,
    pub loop_end: Option<u32>,
    /// Metadata written into the INFO LIST chunk.
    /// Equivalent to: `metadata: Partial<WaveMetadata>`
    pub metadata: WaveMetadata,
}

impl Default for WaveWriteOptions {
    fn default() -> Self {
        Self {
            normalize_audio: true,
            loop_start: None,
            loop_end: None,
            metadata: WaveMetadata::default(),
        }
    }
}

// Note: `DEFAULT_WAV_WRITE_OPTIONS` is in `audio_files/wav.rs`, like TS (it is not part of
// `exports.ts`); see `audio_files::wav::DEFAULT_WAV_WRITE_OPTIONS`.
