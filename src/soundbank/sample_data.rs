//! sample_data.rs
//! purpose: reads the raw data of samples
//! Ported from: src/soundbank/sample_data.ts
//!
//! Not ported: the functions for writing samples to files (`getPCMData`, `isWrittenAsSilence`).

use crate::utils::audio_files::audio_files::{AudioFileInfo, decode, inspect};
use crate::utils::audio_files::wav::WavFileInfo;

/// Decodes raw data (a whole audio file) to exactly the given length in sample points.
/// Longer audio is cut, and missing points become 0.
/// Equivalent to: decodeRawData(rawData, length)
pub fn decode_raw_data(raw_data: &[u8], length: usize) -> Result<Vec<f32>, String> {
    let info = inspect(raw_data);
    if let AudioFileInfo::Wav(WavFileInfo::Wav(wav)) = &info
        && wav.channels != 1
    {
        return Err(format!("Expected one channel, got {}.", wav.channels));
    }
    fit_length(decode(&info)?, length)
}

/// Cuts audio to the given length, or adds zeros.
/// Any number of points may be missing, and a length that doesn't fit in memory is an error.
/// Equivalent to: the end of decodeRawData (the 16-bit points of SF2 samples are padded in the same way)
pub fn fit_length(mut audio_data: Vec<f32>, length: usize) -> Result<Vec<f32>, String> {
    if length > audio_data.len() {
        audio_data
            .try_reserve_exact(length - audio_data.len())
            .map_err(|e| e.to_string())?;
    }
    audio_data.resize(length, 0.0);
    Ok(audio_data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::audio_files::audio_files::audio_to_wav;

    #[test]
    fn test_decode_raw_data_fits_the_length() {
        let (file, _) = audio_to_wav(&[vec![0.5f32, 0.25, -0.5]], 44_100, None);
        let audio = decode_raw_data(&file, 2).unwrap();
        assert_eq!(audio.len(), 2);
        assert!(audio[1] > 0.0);
        let audio = decode_raw_data(&file, 5).unwrap();
        assert_eq!(audio[3..], [0.0, 0.0]);
    }

    #[test]
    fn test_decode_raw_data_rejects_stereo_and_other_data() {
        let (stereo, _) = audio_to_wav(&[vec![0.5f32], vec![0.5]], 44_100, None);
        assert!(decode_raw_data(&stereo, 1).is_err());
        assert!(decode_raw_data(b"OggS", 1).is_err());
        assert!(decode_raw_data(&[], 0).is_err());
    }
}
