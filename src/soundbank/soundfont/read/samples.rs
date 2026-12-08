//! samples.rs
//! purpose: parses soundfont samples
//! Ported from: src/soundbank/soundfont/read/samples.ts
//!
//! - The samples are decoded while they are read (see `basic_sample.rs`).
//! - Not ported: `SoundBankLoadOptions` (memory only) and Ogg Vorbis, so SF3 samples play as silence and the float
//!   data of SF2Pack is never passed.

use crate::soundbank::basic_soundbank::basic_sample::BasicSample;
use crate::soundbank::enums::sample_types;
use crate::soundbank::sample_data::fit_length;
use crate::utils::audio_files::audio_files::get_length;
use crate::utils::audio_files::pcm::{WaveFormat, decode_pcm};
use crate::utils::byte_functions::little_endian::{
    read_little_endian, read_little_endian_indexed, signed_int8,
};
use crate::utils::byte_functions::string::{read_binary_string, read_binary_string_indexed};
use crate::utils::indexed_array::IndexedByteArray;
use crate::utils::loggin::SpessaLog;
use crate::utils::riff_chunk::RIFFChunk;

/// Equivalent to: SF3_BIT_FLAG
pub const SF3_BIT_FLAG: u16 = 0x10;
/// Equivalent to: ROM_BIT_FLAG
pub const ROM_BIT_FLAG: u16 = 0x8000;

/// The size of one shdr record.
const SHDR_BYTE_SIZE: usize = 46;

/// A sample read from a SoundFont file.
/// Equivalent to: class SoundFontSample extends BasicSample
#[derive(Debug)]
pub struct SoundFontSample {
    pub sample: BasicSample,
    /// Linked sample index for retrieving linked samples in sf2.
    /// Equivalent to: linkedSampleIndex
    pub linked_sample_index: usize,
}

/// Links a sample to the other half of its stereo pair.
/// Equivalent to: SoundFontSample.getLinkedSample(samplesArray)
fn get_linked_sample(samples: &mut [SoundFontSample], index: usize) {
    let this = &samples[index];
    if this.sample.linked_sample_idx.is_some() || !this.sample.is_linked() {
        return;
    }
    let name = &this.sample.name;
    let linked_index = this.linked_sample_index;
    let invalid = match samples.get(linked_index) {
        // Log as info because it's common and not really dangerous
        None => Some(format!("Invalid linked sample for {name}. Setting to mono.")),
        // Check for corrupted files (like FluidR3_GM.sf2 that link EVERYTHING to a single sample)
        Some(linked) if linked.sample.linked_sample_idx.is_some() => Some(format!(
            "Invalid linked sample for {name}: {} is already linked to another sample.",
            linked.sample.name
        )),
        // Testcase: pc98_ym2608.sf2
        Some(_) if linked_index == index => Some(format!(
            "Invalid linked sample for {name}: linked to itself."
        )),
        Some(linked) if linked.linked_sample_index == index => None,
        // A pair needs both links, otherwise this one could take the partner of another sample
        Some(linked) => Some(format!(
            "Invalid linked sample for {name}: {} doesn't link back to it.",
            linked.sample.name
        )),
    };
    if let Some(message) = invalid {
        SpessaLog::info(&message);
        samples[index].sample.unlink_sample();
        return;
    }
    // Equivalent to: this.setLinkedSample(linked, this.sampleType)
    let linked_type = match samples[index].sample.sample_type {
        sample_types::LEFT_SAMPLE => sample_types::RIGHT_SAMPLE,
        sample_types::RIGHT_SAMPLE => sample_types::LEFT_SAMPLE,
        other => other,
    };
    samples[index].sample.linked_sample_idx = Some(linked_index);
    let linked = &mut samples[linked_index].sample;
    linked.linked_sample_idx = Some(index);
    linked.sample_type = linked_type;
}

/// Reads the samples from the shdr chunk.
///
/// * `sample_headers_chunk` - The shdr chunk of pdta.
/// * `smpl_data` - The data of the smpl chunk.
/// * `sfe` - If the file is an SFe file, with its samples in containers.
/// * `extension` - The shdr chunk of xdta, with the same amount of records.
///
/// Equivalent to: readSamples(sampleHeadersChunk, smplData, options, sfe, extension)
pub fn read_samples(
    sample_headers_chunk: &mut RIFFChunk,
    smpl_data: &[u8],
    sfe: bool,
    extension: Option<&RIFFChunk>,
) -> Vec<SoundFontSample> {
    let mut samples = Vec::new();
    let data = &mut sample_headers_chunk.data;
    // The last record (EOS) is not a sample
    let end = data.len().saturating_sub(SHDR_BYTE_SIZE);
    while data.current_index < end {
        samples.push(read_sample(
            data,
            smpl_data,
            sfe,
            extension.map(|x| &*x.data),
        ));
    }
    // Link samples
    for i in 0..samples.len() {
        get_linked_sample(&mut samples, i);
    }

    samples
}

/// Equivalent to: subarray(start, end)
fn subarray(data: &[u8], start: u64, end: u64) -> &[u8] {
    let start = start.min(data.len() as u64) as usize;
    let end = end.min(data.len() as u64) as usize;
    &data[start..end.max(start)]
}

/// Reads it into a sample.
/// Equivalent to: readSample(sampleHeaderData, smplData, options, sfe, extension)
fn read_sample(
    sample_header_data: &mut IndexedByteArray,
    smpl_data: &[u8],
    sfe: bool,
    extension: Option<&[u8]>,
) -> SoundFontSample {
    let header_index = sample_header_data.current_index;
    // Read the sample name
    let mut sample_name = read_binary_string_indexed(sample_header_data, 20);
    // The xdta half continues only a full name, a zero byte ends it (SFe 4.0, section 5.5)
    if let Some(extension) = extension
        && sample_name.chars().count() == 20
    {
        sample_name.push_str(&read_binary_string(extension, 20, header_index));
    }

    let mut sample_start_index = read_little_endian_indexed(sample_header_data, 4) as u64;
    let mut sample_end_index = read_little_endian_indexed(sample_header_data, 4) as u64;
    let mut sample_loop_start_index = read_little_endian_indexed(sample_header_data, 4);
    let mut sample_loop_end_index = read_little_endian_indexed(sample_header_data, 4);
    let sample_rate = read_little_endian_indexed(sample_header_data, 4);

    // Read the original sample pitch
    let mut sample_pitch = read_little_endian_indexed(sample_header_data, 1) as u8;
    if sample_pitch > 127 {
        // If it's out of range, then default to 60
        sample_pitch = 60;
    }

    // Read the sample pitch correction
    let sample_pitch_correction =
        signed_int8(read_little_endian_indexed(sample_header_data, 1) as u8);

    // Read the link to the other channel
    let mut sample_link = read_little_endian_indexed(sample_header_data, 2);
    let flags = read_little_endian_indexed(sample_header_data, 2) as u16;

    // The other formats know the length from the data
    let mut sample_length: Option<usize> = None;
    // Xdta extends sample indexes
    if let Some(extension) = extension {
        sample_link |= read_little_endian(extension, 2, header_index + 42) << 16;
        if sfe {
            sample_start_index |= (read_little_endian(extension, 4, header_index + 20) as u64) << 32;
            sample_end_index |= (read_little_endian(extension, 4, header_index + 24) as u64) << 32;
            sample_length = Some(read_little_endian(extension, 4, header_index + 36) as usize);
        }
    }

    // Read sf3
    // https://www.fluidsynth.org/wiki/SoundFont3Format
    // SFe ignores the flag, it's always "compressed" (containerized)
    let compressed = !sfe && (flags & SF3_BIT_FLAG) > 0;
    // SF3 and SFe loop points are already relative to the sample start
    if !sfe && !compressed {
        // A point before the sample start becomes 0,
        // Since the bank can be saved as SFe, which can't store it
        sample_loop_start_index = sample_loop_start_index.saturating_sub(sample_start_index as u32);
        sample_loop_end_index = sample_loop_end_index.saturating_sub(sample_start_index as u32);
    }
    let mut sample = BasicSample::new(
        sample_name,
        sample_rate,
        sample_pitch,
        sample_pitch_correction,
        // Remove the compression flag. SFe ignores the ROM flag too, SF2 keeps it for other players
        flags & !(SF3_BIT_FLAG | if sfe { ROM_BIT_FLAG } else { 0 }),
        sample_loop_start_index,
        sample_loop_end_index,
    );
    if sample_rate == 0 {
        SpessaLog::warn(&format!(
            "Sample {} is invalid: Sample rate is 0 Hz.",
            sample.name
        ));
    }

    // SFe and SF3 store whole files with their offsets in bytes, the others store sample points
    if sfe || compressed {
        let mut data = subarray(smpl_data, sample_start_index, sample_end_index);
        // A container that doesn't lie within the smpl chunk plays as silence (SFe 4.0, section 6.3).
        // Its bytes inside the chunk are dropped, since the decoder could play the cut container
        if sfe
            && (sample_start_index > sample_end_index || sample_end_index > smpl_data.len() as u64)
        {
            SpessaLog::warn(&format!(
                "Sample {} is invalid: Data is not inside the smpl chunk.",
                sample.name
            ));
            data = &[];
            sample_length = Some(0);
        }
        // Only SFe stores the length, SF3 gets it from the data
        let length = sample_length.or_else(|| get_length(data)).unwrap_or(0);
        sample.set_raw_data(data, length);
        if compressed {
            // The SF2 writer stores the stream unchanged
            sample.compressed_data = Some(data.to_vec());
            sample.data_overridden = false;
        }
    } else {
        // An odd last byte of the chunk is not a point
        let points = &smpl_data[..smpl_data.len() & !1];
        let data = subarray(points, sample_start_index * 2, sample_end_index * 2);
        let mut audio_data = decode_pcm(data, WaveFormat::S16le);
        // Points past the end of the smpl chunk are 0, and the sample keeps its length (SFe 4.0, sections 9.2 and 9.3).
        // ROM samples point into the ROM, so they stay as they are
        let full_length = sample_end_index.saturating_sub(sample_start_index) as usize;
        if audio_data.len() < full_length && (flags & ROM_BIT_FLAG) == 0 {
            audio_data = fit_length(audio_data, full_length).unwrap_or_else(|_| {
                // A broken end can ask for more memory than there is. Only this sample is lost then, not the bank
                SpessaLog::warn(&format!(
                    "Sample {} plays as silence: its {full_length} points don't fit in memory.",
                    sample.name
                ));
                Vec::new()
            });
        }
        sample.set_audio_data(audio_data, sample_rate);
    }

    SoundFontSample {
        sample,
        linked_sample_index: sample_link as usize,
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::audio_files::audio_files::audio_to_wav;

    /// One shdr record. `fields` are the start, end, loop start and loop end.
    fn record(name: &str, fields: [u32; 4], link: u16, flags: u16) -> Vec<u8> {
        let mut out = name.as_bytes().to_vec();
        out.resize(20, 0);
        for f in fields {
            out.extend(f.to_le_bytes());
        }
        out.extend(44_100u32.to_le_bytes());
        out.extend([200, 0xfe]);
        out.extend(link.to_le_bytes());
        out.extend(flags.to_le_bytes());
        out
    }

    /// Makes a shdr chunk and adds the terminal record.
    fn shdr(records: &[Vec<u8>]) -> RIFFChunk {
        let mut data = records.concat();
        data.extend(record("EOS", [0; 4], 0, 0));
        RIFFChunk::new("shdr".to_string(), data.len(), IndexedByteArray::from_vec(data))
    }

    fn points(values: &[i16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn test_sf2_sample() {
        let smpl = points(&[0, 16_384, -16_384, 8192]);
        let mut chunk = shdr(&[record("A", [1, 3, 2, 3], 0, 1), record("B", [2, 4, 0, 1], 0, 1)]);
        let s = read_samples(&mut chunk, &smpl, false, None);
        assert_eq!(s.len(), 2);
        let a = &s[0].sample;
        assert_eq!((a.original_key, a.pitch_correction), (60, -2));
        assert_eq!((a.loop_start, a.loop_end), (1, 2));
        assert_eq!(a.audio_data.as_deref().unwrap(), [0.5, -0.5]);
        // Loop points before the sample start become 0
        assert_eq!((s[1].sample.loop_start, s[1].sample.loop_end), (0, 0));
    }

    #[test]
    fn test_sf2_points_past_smpl_are_zero_except_rom() {
        let smpl = points(&[16_384, 16_384]);
        let mut chunk = shdr(&[
            record("A", [1, 4, 0, 0], 0, 1),
            record("R", [1, 4, 0, 0], 0, 1 | ROM_BIT_FLAG),
            record("E", [2, 1, 0, 0], 0, 1),
        ]);
        let s = read_samples(&mut chunk, &smpl, false, None);
        assert_eq!(s[0].sample.audio_data.as_deref().unwrap(), [0.5, 0.0, 0.0]);
        assert_eq!(s[1].sample.audio_data.as_deref().unwrap(), [0.5]);
        assert!(s[2].sample.audio_data.as_deref().unwrap().is_empty());
    }

    #[test]
    fn test_sf3_sample_is_silent() {
        let mut chunk = shdr(&[record("V", [1, 5, 7, 9], 0, 1 | SF3_BIT_FLAG)]);
        let s = read_samples(&mut chunk, b"xOggSx", false, None);
        let v = &s[0].sample;
        assert_eq!((v.sample_type, v.loop_start, v.loop_end), (1, 7, 9));
        assert!(v.audio_data.is_none());
        assert_eq!(v.compressed_data.as_deref().unwrap(), b"OggS");
    }

    #[test]
    fn test_sfe_containers() {
        let (wav, _) = audio_to_wav(&[vec![0.5f32, 0.25, -0.5]], 44_100, None);
        let end = wav.len() as u32;
        let name = "ABCDEFGHIJKLMNOPQRST";
        let mut chunk = shdr(&[
            record(name, [0, end, 1, 2], 1, 1 | SF3_BIT_FLAG | ROM_BIT_FLAG),
            record("cut", [0, end + 1, 1, 2], 0, 1),
        ]);
        // The length is the loop end field plus 4: byte 36
        let mut x = record("UV", [0, 0, 0, 0], 2, 0);
        x[36..40].copy_from_slice(&4u32.to_le_bytes());
        let extension = shdr(&[x.clone(), x]);
        let s = read_samples(&mut chunk, &wav, true, Some(&extension));
        let a = &s[0].sample;
        assert_eq!(a.name, format!("{name}UV"));
        assert_eq!(s[0].linked_sample_index, 0x2_0001);
        assert_eq!((a.sample_type, a.loop_start, a.loop_end), (1, 1, 2));
        let audio = a.audio_data.as_deref().unwrap();
        assert_eq!((audio.len(), audio[3]), (4, 0.0));
        // Outside the smpl chunk
        assert_eq!(s[1].sample.name, "cut");
        assert!(s[1].sample.audio_data.is_none());
    }

    #[test]
    fn test_links() {
        let link = |name: &str, link, flags| record(name, [0; 4], link, flags);
        let mut chunk = shdr(&[
            link("L", 1, sample_types::LEFT_SAMPLE),
            link("R", 0, sample_types::LEFT_SAMPLE),
            link("already", 0, sample_types::RIGHT_SAMPLE),
            link("itself", 3, sample_types::RIGHT_SAMPLE),
            link("one way", 3, sample_types::RIGHT_SAMPLE),
            link("range", 99, sample_types::RIGHT_SAMPLE),
        ]);
        let s = read_samples(&mut chunk, &[], false, None);
        let links: Vec<_> = s
            .iter()
            .map(|s| (s.sample.sample_type, s.sample.linked_sample_idx))
            .collect();
        let mono = (sample_types::MONO_SAMPLE, None);
        assert_eq!(
            links,
            [
                (sample_types::LEFT_SAMPLE, Some(1)),
                (sample_types::RIGHT_SAMPLE, Some(0)),
                mono,
                mono,
                mono,
                mono
            ]
        );
    }
}
