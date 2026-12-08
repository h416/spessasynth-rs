//! audio_files.rs
//! purpose: Tells what audio the raw data of a sample holds, and decodes it.
//! Ported from: src/utils/audio_files/audio_files.ts
//!
//! - Not ported: Ogg Vorbis (`vorbis.ts`, SF3 is out of scope). Such data is `AudioFileInfo::Other`, which plays as
//!   silence.
//! - 16-bit points (TS `kind: "points"`) are decoded by the SoundFont reader itself, so only files get here.
//! - `INFO_CACHE` is not needed: samples are decoded once, while the bank loads.
//! - `readWAV`, `getFormat` and `isCompressed` are API and writer functions.

use crate::utils::audio_files::pcm::decode_pcm;
use crate::utils::audio_files::wav::{
    WavFileInfo, get_wav_length, is_wav_file, read_chunks, read_wav_info, write_wav_file,
};
use crate::utils::WaveWriteOptions;

/// What `inspect` reads from the headers of a file.
/// Equivalent to: AudioFileInfo
#[derive(Debug)]
pub enum AudioFileInfo<'a> {
    Wav(WavFileInfo<'a>),
    /// Anything else, such as FLAC. It can't be decoded
    Other,
}

/// Converts PCM audio data into a fully valid WAV file with 16-bit points.
///
/// # Arguments
/// * `audio_data` - The PCM audio data, one `Vec` per channel.
/// * `sample_rate` - The sample rate, in Hertz.
/// * `options` - Additional options for writing the file; `None` uses the defaults.
///
/// # Returns
/// The binary file and the number of points that were limited.
///
/// Equivalent to: writeWAV(audioData, sampleRate, options), also under its deprecated name audioToWav
pub fn audio_to_wav(
    audio_data: &[Vec<f32>],
    sample_rate: u32,
    options: Option<WaveWriteOptions>,
) -> (Vec<u8>, usize) {
    write_wav_file(audio_data, sample_rate, options)
}

/// Reads what a file holds from its headers. It decodes nothing.
/// Equivalent to: inspect(rawData)
pub fn inspect(raw_data: &[u8]) -> AudioFileInfo<'_> {
    if is_wav_file(raw_data) {
        AudioFileInfo::Wav(read_wav_info(&read_chunks(raw_data, 12)))
    } else {
        AudioFileInfo::Other
    }
}

/// Reads the length of a file without decoding it.
/// Returns the length in sample points, or `None` for data whose length can't be read.
/// Equivalent to: getLength(rawData)
pub fn get_length(raw_data: &[u8]) -> Option<usize> {
    match inspect(raw_data) {
        AudioFileInfo::Wav(WavFileInfo::Wav(info)) => get_wav_length(&info),
        _ => None,
    }
}

/// Decodes a file with one channel.
///
/// TS `decode` returns every channel, and `decodeRawData` rejects files with more than one before calling it.
///
/// Equivalent to: decode(rawData)
pub fn decode(info: &AudioFileInfo) -> Result<Vec<f32>, String> {
    match info {
        AudioFileInfo::Wav(WavFileInfo::Damaged { error, .. }) => Err(error.to_string()),
        AudioFileInfo::Wav(WavFileInfo::Wav(info)) => match info.format {
            Some(format) => Ok(decode_pcm(info.data, format)),
            None => Err(format!(
                "Unsupported WAVE format {} with {} bits per sample.",
                info.tag, info.bits
            )),
        },
        AudioFileInfo::Other => Err("Invalid or unsupported compressed data.".to_string()),
    }
}
