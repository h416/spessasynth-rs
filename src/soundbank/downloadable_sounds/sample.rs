//! sample.rs
//! purpose: DLS wave chunk parsing and SF2 sample conversion.
//! Ported from: src/soundbank/downloadable_sounds/sample.ts
//!
//! TypeScript uses `class DownloadableSoundsSample extends DLSVerifier`; the verifier's static methods are
//! module-level functions in `dls_verifier.rs`.
//!
//! Not ported: `lengthWithoutData` (loading without sample data) and, in the writer, waves other than 16-bit PCM
//! (`getWave`, `keepWave`, `canLoop`).

use crate::soundbank::basic_soundbank::basic_sample::BasicSample;
use crate::soundbank::basic_soundbank::basic_soundbank::BasicSoundBank;
use crate::soundbank::downloadable_sounds::dls_verifier::verify_and_read_list;
use crate::soundbank::downloadable_sounds::wave_sample::WaveSample;
use crate::soundbank::enums::sample_types;
use crate::utils::audio_files::audio_files::{AudioFileInfo, get_length, inspect};
use crate::utils::byte_functions::little_endian::{write_dword, write_word};
use crate::utils::byte_functions::string::{
    get_string_bytes, read_binary_string, read_binary_string_indexed,
};
use crate::utils::indexed_array::IndexedByteArray;
use crate::utils::loggin::SpessaLog;
use crate::utils::riff_chunk::RIFFChunk;

// ---------------------------------------------------------------------------
// DownloadableSoundsSample
// ---------------------------------------------------------------------------

/// A DLS wave sample parsed from a `wave` LIST chunk.
///
/// Equivalent to: class DownloadableSoundsSample extends DLSVerifier
#[derive(Debug)]
pub struct DownloadableSoundsSample {
    /// WaveSample (wsmp chunk) metadata.
    /// Equivalent to: public waveSample = new WaveSample()
    pub wave_sample: WaveSample,

    /// Human-readable name from the INAM sub-chunk.
    /// Equivalent to: public name = "Unnamed sample"
    pub name: String,

    /// The sample rate from the `fmt ` chunk. It is read even for a format that can't be decoded,
    /// or for a wave without its `data` chunk.
    /// Equivalent to: public sampleRate = 44_100
    pub sample_rate: u32,

    /// The `wave` list as a WAV file. The list holds the same chunks as a WAV file, which ignores `wsmp` and `INFO`.
    /// Equivalent to: private file / private chunks
    file: Vec<u8>,
}

impl DownloadableSoundsSample {
    /// Creates a sample from the chunks of its `wave` list.
    fn from_chunks(chunks: &[u8]) -> Self {
        let file = RIFFChunk::write_parts("RIFF", &[b"WAVE", chunks], false).to_vec();
        let sample_rate = match inspect(&file) {
            AudioFileInfo::Wav(wav) => wav.sample_rate(),
            AudioFileInfo::Other => None,
        };
        Self {
            wave_sample: WaveSample::default(),
            name: "Unnamed sample".to_string(),
            sample_rate: sample_rate.unwrap_or(44_100),
            file,
        }
    }

    /// Reads a `wave` list.
    /// Equivalent to: static read(waveChunk, sampleData = true)
    pub fn read(wave_chunk: &mut RIFFChunk) -> Result<Self, String> {
        let mut chunks = verify_and_read_list(wave_chunk, &["wave"])?;
        let mut sample = Self::from_chunks(&(*wave_chunk.data)[4..]);

        // Read sample name
        if let Some(info_chunk) = chunks
            .iter_mut()
            .find(|c| c.header == "LIST" && read_binary_string(&c.data, 4, 0) == "INFO")
        {
            info_chunk.data.current_index = 4; // skip "INFO" FourCC
            while info_chunk.data.current_index < info_chunk.data.len() {
                let mut sub = RIFFChunk::read(&mut info_chunk.data, false, true);
                if sub.header == "INAM" {
                    let size = sub.data.len();
                    let name = read_binary_string_indexed(&mut sub.data, size);
                    sample.name = name.trim().to_string();
                    break;
                }
            }
        }

        // Read wave sample
        if let Some(wsmp) = chunks.iter_mut().find(|c| c.header == "wsmp") {
            sample.wave_sample = WaveSample::read(wsmp)?;
        }

        Ok(sample)
    }

    /// Creates a `DownloadableSoundsSample` from an SF2 `BasicSample`, with 16-bit points.
    ///
    /// Equivalent to: static fromSFSample(sample: BasicSample)
    pub fn from_sf_sample(sample: &mut BasicSample) -> Self {
        let wave_sample = WaveSample::from_sf_sample(sample);
        let mut fmt_data = IndexedByteArray::new(16);
        write_word(&mut fmt_data, 1); // PCM
        write_word(&mut fmt_data, 1); // Channels
        write_dword(&mut fmt_data, sample.sample_rate);
        write_dword(&mut fmt_data, sample.sample_rate * 2); // Average bytes per second
        write_word(&mut fmt_data, 2); // Block align
        write_word(&mut fmt_data, 16); // Bits per sample
        let inam = RIFFChunk::write(
            "INAM",
            &get_string_bytes(&sample.name, true, false),
            false,
            false,
        );
        // The order of gm.dls and other DLS files. DLS 2.2 gives two other orders
        let mut chunks = RIFFChunk::write("fmt ", &fmt_data, false, false).to_vec();
        chunks.extend_from_slice(&wave_sample.write());
        chunks.extend_from_slice(&RIFFChunk::write(
            "data",
            &sample.get_raw_data(false),
            false,
            false,
        ));
        chunks.extend_from_slice(&RIFFChunk::write("INFO", &inam, false, true));
        let mut dls = Self::from_chunks(&chunks);
        dls.name = sample.name.clone();
        dls.wave_sample = wave_sample;
        dls
    }

    /// Converts this DLS sample to an SF2 `BasicSample` and adds it to `sound_bank`.
    ///
    /// Equivalent to: toSFSample(soundBank: BasicSoundBank): void
    pub fn to_sf_sample(&self, sound_bank: &mut BasicSoundBank) {
        // DLS allows tuning to be a SHORT (32767 max), while SF uses BYTE (with 99 max -99 min)
        // Clamp it down and change root key if needed
        let mut original_key = self.wave_sample.unity_note as i32;
        let mut pitch_correction = self.wave_sample.fine_tune as i32;
        let sample_pitch_semitones = pitch_correction / 100;

        original_key += sample_pitch_semitones;
        pitch_correction -= sample_pitch_semitones * 100;

        let mut loop_start = 0u32;
        let mut loop_end = 0u32;
        if let Some(loop_) = self.wave_sample.loops.first() {
            loop_start = loop_.loop_start;
            loop_end = loop_.loop_start.saturating_add(loop_.loop_length);
        }

        let mut sample = BasicSample::new(
            self.name.clone(),
            self.sample_rate,
            original_key.clamp(0, 127) as u8,
            pitch_correction as i8,
            sample_types::MONO_SAMPLE,
            loop_start,
            loop_end,
        );
        sample.set_raw_data(&self.file, get_length(&self.file).unwrap_or(0));
        sound_bank.add_sample(sample);
    }

    /// Serializes this sample to a `wave` LIST RIFF chunk.
    ///
    /// Equivalent to: write()
    pub fn write(&self) -> IndexedByteArray {
        SpessaLog::info(&format!("Saved {} successfully!", self.name));
        RIFFChunk::write_parts("wave", &[&self.file[12..]], true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basic_sample(audio: Vec<f32>) -> BasicSample {
        let mut s = BasicSample::new("Piano".to_string(), 22_050, 60, 0, sample_types::MONO_SAMPLE, 1, 3);
        s.set_audio_data(audio, 22_050);
        s
    }

    /// Writes a sample and reads it back as a chunk, after `edit` changed the bytes.
    fn written(edit: impl Fn(&mut Vec<u8>)) -> RIFFChunk {
        let mut s = basic_sample(vec![0.5, -0.5, 0.25, 0.0]);
        let mut bytes = DownloadableSoundsSample::from_sf_sample(&mut s).write().to_vec();
        edit(&mut bytes);
        RIFFChunk::read(&mut IndexedByteArray::from_vec(bytes), false, true)
    }

    fn to_sf(dls: &DownloadableSoundsSample) -> BasicSample {
        let mut bank = BasicSoundBank::new();
        dls.to_sf_sample(&mut bank);
        bank.samples.remove(0)
    }

    #[test]
    fn test_roundtrip() {
        let dls = DownloadableSoundsSample::read(&mut written(|_| {})).unwrap();
        assert_eq!(dls.name, "Piano");
        let s = to_sf(&dls);
        assert_eq!((s.sample_rate, s.loop_start, s.loop_end), (22_050, 1, 3));
        assert_eq!(s.audio_data.unwrap(), [0.5, -0.5, 0.25, 0.0]);
    }

    #[test]
    fn test_unsupported_waves_are_silent() {
        // LIST, size, "wave", "fmt ", size: the tag is at 20 and the channels are at 22
        for at in [20, 22] {
            let mut chunk = written(|b| b[at] = 2);
            let s = to_sf(&DownloadableSoundsSample::read(&mut chunk).unwrap());
            assert!(s.audio_data.is_none());
            assert_eq!(s.sample_rate, 22_050);
        }
    }

    #[test]
    fn test_wave_without_fmt_is_silent() {
        let s = to_sf(&DownloadableSoundsSample::read(&mut written(|b| b[12] = b'x')).unwrap());
        assert!(s.audio_data.is_none());
        assert_eq!(s.sample_rate, 44_100);
    }

    #[test]
    fn test_fine_tune_folds_into_the_key() {
        let mut dls = DownloadableSoundsSample::read(&mut written(|_| {})).unwrap();
        for (fine_tune, key, correction) in [(250, 62, 50), (-150, 59, -50)] {
            dls.wave_sample.fine_tune = fine_tune;
            let s = to_sf(&dls);
            assert_eq!((s.original_key, s.pitch_correction), (key, correction));
        }
    }
}
