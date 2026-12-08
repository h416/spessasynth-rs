//! wav.rs
//! purpose: Reads the WAV files of samples and writes WAV files.
//! Ported from: src/utils/audio_files/wav.ts
//!
//! Not ported: `readWAVFile` (API), `getFormatChunks` and `getWAVHeader` for other formats than 16-bit PCM
//! (`write_wav_file` only writes that one).

use crate::utils::audio_files::pcm::{WaveFormat, encode_pcm_s16le};
use crate::utils::byte_functions::little_endian::{read_little_endian, write_dword, write_word};
use crate::utils::byte_functions::string::write_binary_string_indexed;
use crate::utils::fill_with_defaults::fill_with_defaults;
use crate::utils::indexed_array::IndexedByteArray;
use crate::utils::riff_chunk::RIFFChunk;
use crate::utils::{WaveMetadata, WaveWriteOptions};

/// Default WAV write options.
/// Equivalent to: DEFAULT_WAV_WRITE_OPTIONS
pub const DEFAULT_WAV_WRITE_OPTIONS: WaveWriteOptions = WaveWriteOptions {
    normalize_audio: true,
    loop_start: None,
    loop_end: None,
    metadata: WaveMetadata {
        title: None,
        artist: None,
        album: None,
        genre: None,
    },
};

/// The format tag of a point format. The bits per sample come from the size of a point.
/// Equivalent to: FORMAT_TAGS
fn format_tag(format: WaveFormat) -> u32 {
    match format {
        WaveFormat::U8 | WaveFormat::S16le | WaveFormat::S24le | WaveFormat::S32le => 1,
        WaveFormat::F32le | WaveFormat::F64le => 3,
        WaveFormat::Alaw => 6,
    }
}

/// WAVE_FORMAT_EXTENSIBLE has the real format tag in its SubFormat field.
/// Equivalent to: EXTENSIBLE_TAG
const EXTENSIBLE_TAG: u32 = 0xfffe;

/// Equivalent to: interface WAVChunk
#[derive(Debug, Clone, Copy)]
pub struct WavChunk<'a> {
    pub id: &'a [u8],
    pub data: &'a [u8],
}

/// A WAV file with a complete `fmt ` and `data` chunk.
/// Equivalent to: interface WAVInfo (without `fmt`, which only the DLS writer reads)
#[derive(Debug)]
pub struct WavInfo<'a> {
    /// The format tag. For `WAVE_FORMAT_EXTENSIBLE` it's the one of its SubFormat.
    pub tag: u32,
    pub channels: usize,
    pub sample_rate: u32,
    pub bits: u32,
    /// The size of a block. A PCM block holds one point of each channel, a compressed one holds more.
    pub block_align: usize,
    /// The format of the points, only if they can be decoded.
    pub format: Option<WaveFormat>,
    /// The first `fact` and `data` chunks without their headers. The data is cut where the file ends.
    pub fact: Option<&'a [u8]>,
    pub data: &'a [u8],
}

/// A WAV file, or one without a complete `fmt ` or `data` chunk or without channels.
/// Such a damaged file still has the sample rate if its `fmt ` chunk holds it, since a DLS sample takes its rate from there,
/// and the error that says what is wrong with it.
/// Equivalent to: type WAVFileInfo
#[derive(Debug)]
pub enum WavFileInfo<'a> {
    Wav(WavInfo<'a>),
    Damaged {
        sample_rate: Option<u32>,
        error: &'static str,
    },
}

impl WavFileInfo<'_> {
    /// The sample rate, if the file has one.
    /// Equivalent to: WAVFileInfo.sampleRate
    pub fn sample_rate(&self) -> Option<u32> {
        match self {
            WavFileInfo::Wav(info) => Some(info.sample_rate),
            WavFileInfo::Damaged { sample_rate, .. } => *sample_rate,
        }
    }
}

/// Checks if the data starts like a WAV file.
/// Equivalent to: isWAVFile(data)
pub fn is_wav_file(data: &[u8]) -> bool {
    data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE".as_slice())
}

/// Splits data into RIFF chunks, up to the end of the data. A chunk that is too long ends with the data.
/// Equivalent to: readChunks(data, offset)
pub fn read_chunks(data: &[u8], mut offset: usize) -> Vec<WavChunk<'_>> {
    // Chunk IDs are letters and digits with optional trailing spaces, a pad byte is usually zero
    let is_four_cc = |at: usize| {
        let Some(id) = data.get(at..at + 4) else {
            return false;
        };
        let letters = id.iter().take_while(|b| b.is_ascii_alphanumeric()).count();
        letters > 0 && id[letters..].iter().all(|&b| b == b' ')
    };
    let size_at = |at: usize| read_little_endian(data, 4, at + 4) as usize;
    let fits = |at: usize| at + 8 + size_at(at) <= data.len();
    let mut chunks = Vec::new();
    while offset + 8 <= data.len() {
        let size = size_at(offset);
        // Some files have a lot of zeros between or after the chunks, and no chunk name starts with one.
        // A name of four zeros followed by a size that fits is a chunk though, and it is skipped whole.
        // Its pad byte, if there is one, is zero and gets skipped here next
        if data[offset] == 0 {
            let is_chunk = data[offset..offset + 4] == [0; 4] && size > 0 && fits(offset);
            offset += if is_chunk { 8 + size } else { 1 };
            continue;
        }
        let end = offset + 8 + size;
        chunks.push(WavChunk {
            id: &data[offset..offset + 4],
            data: &data[offset + 8..end.min(data.len())],
        });
        if size % 2 == 0 {
            offset = end;
            continue;
        }
        // An odd size is followed by a pad byte, but some files don't have it.
        // If a name could start both at the end and one byte later, the one whose size fits the data wins.
        // A missing pad byte is still missed when both fit, as with a "data" chunk under 256 bytes whose audio starts with 0
        let name_at_end = is_four_cc(end);
        let name_after_pad = is_four_cc(end + 1);
        let has_pad = !name_at_end || (name_after_pad && (fits(end + 1) || !fits(end)));
        offset = if has_pad { end + 1 } else { end };
    }
    chunks
}

/// Reads the format of a WAV file from its chunks, without decoding anything.
/// Equivalent to: readWAVInfo(chunks)
pub fn read_wav_info<'a>(chunks: &[WavChunk<'a>]) -> WavFileInfo<'a> {
    // The first chunk of each kind counts
    let find = |id: &[u8]| chunks.iter().find(|c| c.id == id).map(|c| c.data);
    let fmt = find(b"fmt ");
    let damaged = |error| WavFileInfo::Damaged {
        sample_rate: fmt
            .filter(|f| f.len() >= 8)
            .map(|f| read_little_endian(f, 4, 4)),
        error,
    };
    let (Some(fmt), Some(data)) = (fmt.filter(|f| f.len() >= 16), find(b"data")) else {
        return damaged("The WAVE file has no complete fmt or data chunk.");
    };
    let channels = read_little_endian(fmt, 2, 2) as usize;
    if channels == 0 {
        return damaged("The WAVE file has no channels.");
    }
    let mut tag = read_little_endian(fmt, 2, 0);
    if tag == EXTENSIBLE_TAG {
        // The real tag starts the SubFormat at byte 24
        if fmt.len() < 26 {
            return damaged("The WAVE file has an incomplete WAVE_FORMAT_EXTENSIBLE fmt chunk.");
        }
        tag = read_little_endian(fmt, 2, 24);
    }
    let bits = read_little_endian(fmt, 2, 14);
    WavFileInfo::Wav(WavInfo {
        tag,
        channels,
        sample_rate: read_little_endian(fmt, 4, 4),
        bits,
        block_align: read_little_endian(fmt, 2, 12) as usize,
        format: WaveFormat::ALL
            .into_iter()
            .find(|&f| format_tag(f) == tag && f.bytes_per_point() as u32 * 8 == bits),
        fact: find(b"fact"),
        data,
    })
}

/// Counts the points in an MS or IMA ADPCM block of the given size, the way ffmpeg does.
/// A block starts with a header for each channel that holds the first points, and every point after it takes 4 bits.
/// Returns the points, or 0 if the block is too small for its headers.
/// Equivalent to: getADPCMPoints(tag, channels, size)
fn get_adpcm_points(tag: u32, channels: usize, size: usize) -> usize {
    // MS ADPCM: 7 bytes of header per channel hold 2 points
    if tag == 2 {
        return match size.checked_sub(7 * channels) {
            Some(rest) => 2 + rest * 2 / channels,
            None => 0,
        };
    }
    // IMA ADPCM: 4 bytes of header per channel hold 1 point, then every 4 bytes of a channel hold 8 points
    match size.checked_sub(4 * channels) {
        Some(rest) => 1 + rest / (4 * channels) * 8,
        None => 0,
    }
}

/// Gets the length of a WAV file in sample points, without decoding it.
/// Returns the length, or `None` if a compressed format has no length that can be read.
/// Equivalent to: getWAVLength(info)
pub fn get_wav_length(info: &WavInfo) -> Option<usize> {
    if let Some(format) = info.format {
        return Some(info.data.len() / (format.bytes_per_point() * info.channels));
    }
    // Compressed formats store the length in the fact chunk
    let fact_length = info
        .fact
        .filter(|f| f.len() >= 4)
        .map(|f| read_little_endian(f, 4, 0) as usize);
    let is_adpcm = info.tag == 2 || (info.tag == 0x11 && info.bits == 4);
    let block_points = if is_adpcm {
        get_adpcm_points(info.tag, info.channels, info.block_align)
    } else {
        0
    };
    if block_points == 0 {
        return fact_length;
    }
    // The fact length of ADPCM is often a little too long, so the points of the blocks limit it
    let length = info.data.len() / info.block_align * block_points
        + get_adpcm_points(info.tag, info.channels, info.data.len() % info.block_align);
    Some(length.min(fact_length.unwrap_or(length)))
}

/// Writes PCM audio data as a WAV file with 16-bit points. See `audio_files::audio_to_wav`.
/// Equivalent to: writeWAVFile(audioData, sampleRate, options)
pub fn write_wav_file(
    audio_data: &[Vec<f32>],
    sample_rate: u32,
    options: Option<WaveWriteOptions>,
) -> (Vec<u8>, usize) {
    let full_options = fill_with_defaults(options, DEFAULT_WAV_WRITE_OPTIONS);
    let metadata = &full_options.metadata;

    // The chunks after the audio
    let mut extra: Vec<u8> = Vec::new();
    let mut info: Vec<u8> = Vec::new();
    let text_chunk = |four_cc, text: &str| {
        RIFFChunk::write_parts(four_cc, &[text.as_bytes(), &[0]], false).to_vec()
    };
    // WAV_INFO_CHUNKS: the INFO chunks of the metadata, in the order they are written
    for (four_cc, text) in [
        ("IART", &metadata.artist),
        ("IPRD", &metadata.album),
        ("IGNR", &metadata.genre),
        ("INAM", &metadata.title),
    ] {
        if let Some(text) = text.as_ref().filter(|t| !t.is_empty()) {
            info.extend(text_chunk(four_cc, text));
        }
    }
    if !info.is_empty() {
        let comment = text_chunk("ICMT", "Created with SpessaSynth");
        extra.extend_from_slice(&RIFFChunk::write_parts("INFO", &[&comment, &info], true));
    }
    if let (Some(loop_start), Some(loop_end)) = (full_options.loop_start, full_options.loop_end) {
        let mut cue = IndexedByteArray::new(4 + 2 * 24);
        write_dword(&mut cue, 2); // Cue points count
        for (id, point) in [loop_start, loop_end].into_iter().enumerate() {
            write_dword(&mut cue, id as u32); // DwIdentifier
            write_dword(&mut cue, 0); // DwPosition
            write_binary_string_indexed(&mut cue, "data", 0); // FccChunk
            write_dword(&mut cue, 0); // ChunkStart, always 0
            write_dword(&mut cue, 0); // BlockStart, always 0
            write_dword(&mut cue, point); // SampleOffset
        }
        extra.extend_from_slice(&RIFFChunk::write("cue ", &cue, false, false));
    }

    let mut gain = 1.0;
    if full_options.normalize_audio {
        let mut peak: f64 = 0.0;
        for channel in audio_data {
            for &point in channel {
                let value = (point as f64).abs();
                if value > peak {
                    peak = value;
                }
            }
        }
        if peak > 0.0 {
            // The largest integer is one step below 1
            let limit = 1.0 - 1.0 / 32_768.0;
            gain = limit / peak;
        }
    }

    let block_align = audio_data.len() * 2;
    let data_size = block_align * audio_data[0].len();
    let riff_size = 4 + 24 + 8 + data_size + extra.len();
    if riff_size > 0xffff_ffff {
        panic!("The audio is too long for a WAV file.");
    }
    let mut header = IndexedByteArray::new(44);
    write_binary_string_indexed(&mut header, "RIFF", 0);
    write_dword(&mut header, riff_size as u32);
    write_binary_string_indexed(&mut header, "WAVE", 0);
    write_binary_string_indexed(&mut header, "fmt ", 0);
    write_dword(&mut header, 16);
    write_word(&mut header, format_tag(WaveFormat::S16le));
    write_word(&mut header, audio_data.len() as u32);
    write_dword(&mut header, sample_rate);
    write_dword(&mut header, sample_rate * block_align as u32);
    write_word(&mut header, block_align as u32);
    write_word(&mut header, 16);
    write_binary_string_indexed(&mut header, "data", 0);
    write_dword(&mut header, data_size as u32);

    let mut file = vec![0u8; header.len() + data_size];
    file[..header.len()].copy_from_slice(&header);
    let limited = encode_pcm_s16le(audio_data, &mut file[header.len()..], gain);
    file.extend_from_slice(&extra);
    (file, limited)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::audio_files::audio_files::audio_to_wav;

    // Helper: read a little-endian u32 from a byte slice at the given offset.
    fn read_u32_le(data: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
    }

    // Helper: read a little-endian u16 from a byte slice at the given offset.
    fn read_u16_le(data: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
    }

    // Helper: read a signed little-endian i16 from a byte slice at the given offset.
    fn read_i16_le(data: &[u8], offset: usize) -> i16 {
        i16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
    }

    // --- WAV header structure ---

    #[test]
    fn test_riff_header_magic() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
    }

    #[test]
    fn test_fmt_chunk_pcm_fields() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        assert_eq!(read_u32_le(&wav, 16), 16); // fmt chunk size
        assert_eq!(read_u16_le(&wav, 20), 1); // PCM format
        assert_eq!(read_u16_le(&wav, 34), 16); // bits per sample
    }

    #[test]
    fn test_mono_channel_count() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        assert_eq!(read_u16_le(&wav, 22), 1); // num channels
    }

    #[test]
    fn test_stereo_channel_count() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4], vec![0.0f32; 4]], 44100, None);
        assert_eq!(read_u16_le(&wav, 22), 2); // num channels
    }

    #[test]
    fn test_sample_rate_field() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 48000, None);
        assert_eq!(read_u32_le(&wav, 24), 48000);
    }

    #[test]
    fn test_byte_rate_mono() {
        // byte_rate = sample_rate * num_channels * bytes_per_sample
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        assert_eq!(read_u32_le(&wav, 28), 44100 * 1 * 2);
    }

    #[test]
    fn test_byte_rate_stereo() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4], vec![0.0f32; 4]], 44100, None);
        assert_eq!(read_u32_le(&wav, 28), 44100 * 2 * 2);
    }

    #[test]
    fn test_block_align_mono() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        assert_eq!(read_u16_le(&wav, 32), 1 * 2); // 1 channel * 2 bytes
    }

    #[test]
    fn test_block_align_stereo() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4], vec![0.0f32; 4]], 44100, None);
        assert_eq!(read_u16_le(&wav, 32), 2 * 2); // 2 channels * 2 bytes
    }

    // --- File size consistency ---

    #[test]
    fn test_total_size_mono() {
        // total = 44 (header) + 4 samples * 1 ch * 2 bytes
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        assert_eq!(wav.len(), 44 + 4 * 1 * 2);
    }

    #[test]
    fn test_total_size_stereo() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4], vec![0.0f32; 4]], 44100, None);
        assert_eq!(wav.len(), 44 + 4 * 2 * 2);
    }

    #[test]
    fn test_riff_size_field_mono() {
        // RIFF size field = total - 8
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        let reported = read_u32_le(&wav, 4) as usize;
        assert_eq!(reported, wav.len() - 8);
    }

    #[test]
    fn test_data_chunk_size_field() {
        // data chunk size at offset 40 = num_samples * num_channels * 2
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        assert_eq!(read_u32_le(&wav, 40), 4 * 1 * 2);
    }

    // --- Sample data / normalization ---

    #[test]
    fn test_silence_writes_zeros() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        // All 8 PCM bytes (4 samples * 2 bytes) should be zero
        for &b in &wav[44..52] {
            assert_eq!(b, 0);
        }
    }

    #[test]
    fn test_normalize_peak_sample() {
        // With normalization, the peak f32 sample (0.5) should map to ≈ 32767
        let samples = vec![0.0f32, 0.5, -0.5, 0.25];
        let (wav, _) = audio_to_wav(&[samples], 44100, None); // normalize_audio = true by default
        let peak = read_i16_le(&wav, 44 + 2); // second sample (0.5) → should be 32767
        assert_eq!(peak, 32767);
    }

    #[test]
    fn test_no_normalize_limits_full_scale() {
        // Without normalization, a 1.0 sample is limited to 32767
        let opts = WaveWriteOptions {
            normalize_audio: false,
            ..Default::default()
        };
        let (wav, _) = audio_to_wav(&[vec![1.0f32]], 44100, Some(opts));
        let sample = read_i16_le(&wav, 44);
        assert_eq!(sample, 32767);
    }

    #[test]
    fn test_full_negative_sample_no_normalize() {
        let opts = WaveWriteOptions {
            normalize_audio: false,
            ..Default::default()
        };
        let (wav, _) = audio_to_wav(&[vec![-1.0f32]], 44100, Some(opts));
        let sample = read_i16_le(&wav, 44);
        assert_eq!(sample, -32768);
    }

    #[test]
    fn test_stereo_interleaving() {
        // left=[1.0], right=[-1.0] → interleaved as [left_sample, right_sample]
        let opts = WaveWriteOptions {
            normalize_audio: false,
            ..Default::default()
        };
        let left = vec![1.0f32];
        let right = vec![-1.0f32];
        let (wav, _) = audio_to_wav(&[left, right], 44100, Some(opts));
        let l = read_i16_le(&wav, 44);
        let r = read_i16_le(&wav, 46);
        assert_eq!(l, 32767);
        assert_eq!(r, -32768);
    }

    // --- INFO chunk (metadata) ---

    #[test]
    fn test_no_metadata_no_info_chunk() {
        // Default options → no metadata → total size = 44 + data only
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 2]], 44100, None);
        assert_eq!(wav.len(), 44 + 2 * 2);
    }

    #[test]
    fn test_metadata_adds_list_chunk() {
        let opts = WaveWriteOptions {
            metadata: WaveMetadata {
                title: Some("Test".to_string()),
                ..Default::default()
            },
            ..Default::default()
        };
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 2]], 44100, Some(opts));
        // Should be larger than header + data alone
        assert!(wav.len() > 44 + 2 * 2);
        // The INFO LIST chunk begins right after the data
        let data_end = 44 + 2 * 2;
        assert_eq!(&wav[data_end..data_end + 4], b"LIST");
    }

    #[test]
    fn test_riff_size_with_metadata() {
        let opts = WaveWriteOptions {
            metadata: WaveMetadata {
                artist: Some("Artist".to_string()),
                ..Default::default()
            },
            ..Default::default()
        };
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 2]], 44100, Some(opts));
        let reported = read_u32_le(&wav, 4) as usize;
        assert_eq!(reported, wav.len() - 8);
    }

    // --- CUE chunk (loop points) ---

    #[test]
    fn test_no_loop_no_cue_chunk() {
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, None);
        assert_eq!(wav.len(), 44 + 4 * 2);
    }

    #[test]
    fn test_loop_adds_cue_chunk() {
        let opts = WaveWriteOptions {
            loop_start: Some(0),
            loop_end: Some(44100),
            ..Default::default()
        };
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, Some(opts));
        assert!(wav.len() > 44 + 4 * 2);
        let data_end = 44 + 4 * 2;
        assert_eq!(&wav[data_end..data_end + 4], b"cue ");
    }

    #[test]
    fn test_cue_chunk_sample_offsets() {
        // The loop points are sample offsets
        let opts = WaveWriteOptions {
            loop_start: Some(44100),
            loop_end: Some(88200),
            normalize_audio: false,
            ..Default::default()
        };
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, Some(opts));
        let data_end = 44 + 4 * 2;
        // cue chunk: "cue " (4) + size (4) + count (4) + cue_start (24) + cue_end (24)
        // cue_start SampleOffset is at data_end + 8 + 4 + 20 = data_end + 32
        let start_offset = data_end + 8 + 4 + 20; // skip header, count, and first 20 bytes of cue_start
        let end_offset = data_end + 8 + 4 + 24 + 20; // same for cue_end
        assert_eq!(read_u32_le(&wav, start_offset), 44100);
        assert_eq!(read_u32_le(&wav, end_offset), 88200);
    }

    #[test]
    fn test_riff_size_with_loop() {
        let opts = WaveWriteOptions {
            loop_start: Some(0),
            loop_end: Some(22050),
            ..Default::default()
        };
        let (wav, _) = audio_to_wav(&[vec![0.0f32; 4]], 44100, Some(opts));
        let reported = read_u32_le(&wav, 4) as usize;
        assert_eq!(reported, wav.len() - 8);
    }

    // --- Reading ---

    fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    fn fmt(tag: u16, channels: u16, bits: u16, block_align: u16) -> Vec<u8> {
        let mut out = tag.to_le_bytes().to_vec();
        out.extend(channels.to_le_bytes());
        out.extend(22_050u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(block_align.to_le_bytes());
        out.extend(bits.to_le_bytes());
        out
    }

    #[test]
    fn test_read_chunks_zeros_and_missing_pad() {
        let mut data = chunk(b"aaaa", &[1, 2, 3]);
        // No pad byte after the odd chunk, then zeros
        data.extend(chunk(b"bbb ", &[4]));
        data.extend([0; 5]);
        data.extend(chunk(b"cccc", &[5, 6]));
        let ids: Vec<_> = read_chunks(&data, 0).iter().map(|c| (c.id.to_vec(), c.data.len())).collect();
        assert_eq!(ids, [(b"aaaa".to_vec(), 3), (b"bbb ".to_vec(), 1), (b"cccc".to_vec(), 2)]);
    }

    #[test]
    fn test_read_chunks_cuts_at_the_end() {
        let mut data = chunk(b"data", &[1, 2, 3, 4]);
        data.truncate(10);
        assert_eq!(read_chunks(&data, 0)[0].data, [1, 2]);
    }

    #[test]
    fn test_read_wav_info_formats() {
        let data = chunk(b"data", &[0; 12]);
        let read = |f: &[u8]| {
            let file = [chunk(b"fmt ", f), data.clone()].concat();
            match read_wav_info(&read_chunks(&file, 0)) {
                WavFileInfo::Wav(i) => Ok((i.format, get_wav_length(&i))),
                WavFileInfo::Damaged { sample_rate, .. } => Err(sample_rate),
            }
        };
        assert_eq!(read(&fmt(1, 1, 24, 3)), Ok((Some(WaveFormat::S24le), Some(4))));
        assert_eq!(read(&fmt(3, 1, 32, 4)), Ok((Some(WaveFormat::F32le), Some(3))));
        assert_eq!(read(&fmt(1, 2, 16, 4)), Ok((Some(WaveFormat::S16le), Some(3))));
        assert_eq!(read(&fmt(7, 1, 8, 1)), Ok((None, None)));
        // MS ADPCM: 12 bytes are 2 + 5 * 2 points
        assert_eq!(read(&fmt(2, 1, 4, 12)), Ok((None, Some(12))));
        assert_eq!(read(&fmt(1, 0, 16, 2)), Err(Some(22_050)));
        assert_eq!(read(&[0; 4]), Err(None));
        // WAVE_FORMAT_EXTENSIBLE
        let mut ext = fmt(0xfffe, 1, 16, 2);
        ext.extend([22, 0, 16, 0, 0, 0, 0, 0]);
        assert_eq!(read(&ext), Err(Some(22_050)));
        ext.extend([1, 0]);
        assert_eq!(read(&ext), Ok((Some(WaveFormat::S16le), Some(6))));
    }
}
