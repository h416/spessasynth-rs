//! voice_cache.rs
//! purpose: Cached voice data for the synthesizer.
//! Ported from: src/synthesizer/audio_engine/voice/voice_cache.ts

use crate::soundbank::basic_soundbank::generator_types::generator_types as gt;
use crate::soundbank::basic_soundbank::generator_types::{GENERATORS_AMOUNT, GeneratorType, PRE_VOICE_GENERATORS};
pub use crate::soundbank::basic_soundbank::modulator::Modulator;
use crate::soundbank::basic_soundbank::basic_sample::BasicSample as BankSample;
use crate::soundbank::types::VoiceParameters as BankVoiceParameters;

/// Generators whose modulators are ignored (SFe 4.0, section 7.1).
/// The first ones act before the voice exists. The rest are not plain values: the spec allows modulating them,
/// but does not recommend it, so they keep the values the bank stores. The sample offsets are not plain values
/// either, but they are modulated, as they always were.
/// Equivalent to: UNMODULATED_GENERATORS.has(destination)
fn is_unmodulated_generator(destination: GeneratorType) -> bool {
    PRE_VOICE_GENERATORS.contains(&destination)
        || destination == gt::OVERRIDING_ROOT_KEY
        || destination == gt::EXCLUSIVE_CLASS
        || destination == gt::SAMPLE_MODES
}

/// Modulators on the generators that are not plain values are ignored (SFe 4.0, section 7.1).
/// Equivalent to: voiceParams.modulators.filter((m) => !UNMODULATED_GENERATORS.has(m.destination))
fn modulated_only(modulators: Vec<Modulator>) -> Vec<Modulator> {
    modulators
        .into_iter()
        .filter(|m| !is_unmodulated_generator(m.destination))
        .collect()
}

/// Minimal sample data needed by CachedVoice construction.
/// The caller copies these out of the sound bank's `BasicSample` so the cache does not
/// borrow the sound bank.
/// Equivalent to: BasicSample (fields consumed in voice_cache.ts)
pub struct BasicSample {
    /// Original pitch as a MIDI note number.
    pub original_key: i16,
    /// Loop start position in sample points.
    pub loop_start: u32,
    /// Loop end position in sample points.
    pub loop_end: u32,
    /// Sample rate in Hz.
    pub sample_rate: f64,
    /// Pitch correction in cents.
    pub pitch_correction: f64,
    /// PCM audio data (f32 normalised).
    pub audio_data: Vec<f32>,
}

/// The sample data a voice plays.
/// A sample with a rate of 0, with data that can't be decoded or without data is played as silence.
/// It starts no voice, but its zone still ends the other voices of its exclusive class in note on (SFe 4.0, section 6.3).
/// SFe leaves samples with less than 2 points to the synthesizer, and core treats them the same way
/// Equivalent to: if (sample.sampleRate > 0 && sample.sampleLength >= 2) this.sampleData = sample.getPlayableAudio();
fn playable_audio(sample_rate: f64, audio_data: Option<&Vec<f32>>) -> Option<Vec<f32>> {
    audio_data
        .filter(|data| sample_rate > 0.0 && data.len() >= 2)
        .cloned()
}

/// Input parameters for creating a CachedVoice.
/// (TS defines it in soundbank/types.ts; kept next to its only user.)
/// Equivalent to: VoiceParameters
pub struct VoiceParameters {
    /// SoundFont2 generator values (Int16Array in TypeScript).
    pub generators: Vec<i16>,
    /// Modulators for this voice.
    pub modulators: Vec<Modulator>,
    /// The sample to use.
    pub sample: BasicSample,
}

/// Represents a cached voice ready for playback.
/// Equivalent to: CachedVoice
#[derive(Clone)]
pub struct CachedVoice {
    /// Sample data of this voice. None if the sample is played as silence, which starts no voice.
    pub sample_data: Option<Vec<f32>>,
    /// The unmodulated (copied to) generators of the voice.
    pub generators: Vec<i16>,
    /// The voice's modulators.
    pub modulators: Vec<Modulator>,
    /// Exclusive class number for hi-hats etc.
    pub exclusive_class: i16,
    /// Target key of the voice (can be overridden by generators).
    pub target_key: i16,
    /// Target velocity of the voice (can be overridden by generators).
    pub velocity: i16,
    /// MIDI root key of the sample.
    pub root_key: i16,
    /// Start position of the loop.
    pub loop_start: u32,
    /// End position of the loop.
    pub loop_end: u32,
    /// Playback step (rate) for sample pitch correction.
    pub playback_step: f64,
}

impl CachedVoice {
    /// Creates a new CachedVoice from voice parameters.
    /// Equivalent to: new CachedVoice(voiceParams, midiNote, velocity, sampleRate)
    pub fn new(
        voice_params: VoiceParameters,
        midi_note: u8,
        velocity: u8,
        sample_rate: f64,
    ) -> Self {
        let sample = &voice_params.sample;
        let generators = &voice_params.generators;

        // Root key override
        let root_key = if generators[gt::OVERRIDING_ROOT_KEY as usize] > -1 {
            generators[gt::OVERRIDING_ROOT_KEY as usize]
        } else {
            sample.original_key
        };

        // Key override
        let target_key = if generators[gt::KEY_NUM as usize] > -1 {
            generators[gt::KEY_NUM as usize]
        } else {
            midi_note as i16
        };

        // Velocity override
        // Note: use a separate velocity to not override the cached velocity.
        // Testcase: LiveHQ Natural SoundFont GM - the Glockenspiel preset
        let effective_velocity = if generators[gt::VELOCITY as usize] > -1 {
            generators[gt::VELOCITY as usize]
        } else {
            velocity as i16
        };

        let exclusive_class = generators[gt::EXCLUSIVE_CLASS as usize];

        // Create the sample for the wavetable oscillator.
        // Offsets are calculated at note on time (to allow for modulation of them).
        let loop_start = sample.loop_start;
        let loop_end = sample.loop_end;
        let sample_data = playable_audio(sample.sample_rate, Some(&sample.audio_data));
        let playback_step =
            (sample.sample_rate / sample_rate) * (2.0_f64).powf(sample.pitch_correction / 1200.0); // Cent tuning
        // SampleModes is read at note on, after the modulators

        // Borrows of voice_params fields end here; move owned fields into CachedVoice.
        let VoiceParameters {
            generators,
            modulators,
            sample: _,
        } = voice_params;

        Self {
            sample_data,
            generators,
            modulators: modulated_only(modulators),
            exclusive_class,
            target_key,
            velocity: effective_velocity,
            root_key,
            loop_start,
            loop_end,
            playback_step,
        }
    }

    /// Constructs a CachedVoice from real bank-loaded VoiceParameters and sample fields.
    ///
    /// This bridges the gap between `soundbank::types::VoiceParameters` (which uses
    /// `[i16; GENERATORS_AMOUNT]` and a sample index) and the cached voice representation.
    ///
    /// # Parameters
    /// - `vp`: Voice parameters from `BasicPreset::get_voice_parameters`
    /// - `sample`: The sample of the bank, already decoded
    /// - `midi_note`: MIDI note number for this note-on
    /// - `velocity`: Note velocity (0-127)
    /// - `playback_rate_hz`: Synthesizer's output sample rate
    ///
    /// Equivalent to: new CachedVoice(voiceParams, midiNote, velocity, sampleRate)
    pub fn from_bank_params(
        vp: BankVoiceParameters,
        sample: &BankSample,
        midi_note: u8,
        velocity: u8,
        playback_rate_hz: f64,
    ) -> Self {
        let generators = &vp.generators;

        // Root key override
        let root_key = if generators[gt::OVERRIDING_ROOT_KEY as usize] > -1 {
            generators[gt::OVERRIDING_ROOT_KEY as usize]
        } else {
            sample.original_key as i16
        };

        // Key override
        let target_key = if generators[gt::KEY_NUM as usize] > -1 {
            generators[gt::KEY_NUM as usize]
        } else {
            midi_note as i16
        };

        // Velocity override
        let effective_velocity = if generators[gt::VELOCITY as usize] > -1 {
            generators[gt::VELOCITY as usize]
        } else {
            velocity as i16
        };

        let exclusive_class = generators[gt::EXCLUSIVE_CLASS as usize];
        // SampleModes is read at note on, after the modulators
        let playback_step = (sample.sample_rate as f64 / playback_rate_hz)
            * (2.0_f64).powf(sample.pitch_correction as f64 / 1200.0);

        Self {
            sample_data: playable_audio(sample.sample_rate as f64, sample.audio_data.as_ref()),
            generators: vp.generators.to_vec(),
            // Modulators on the generators that are not plain values are ignored (SFe 4.0, section 7.1)
            modulators: modulated_only(vp.modulators),
            exclusive_class,
            target_key,
            velocity: effective_velocity,
            root_key,
            loop_start: sample.loop_start,
            loop_end: sample.loop_end,
            playback_step,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soundbank::basic_soundbank::generator_types::{
        DEFAULT_GENERATOR_VALUES, generator_types as gt,
    };

    /// Builds a generators Vec initialised to SF2 default values.
    fn default_generators() -> Vec<i16> {
        DEFAULT_GENERATOR_VALUES.to_vec()
    }

    /// Builds a minimal BasicSample for testing.
    fn make_sample(
        original_key: i16,
        loop_start: u32,
        loop_end: u32,
        sample_rate: f64,
        pitch_correction: f64,
    ) -> BasicSample {
        BasicSample {
            original_key,
            loop_start,
            loop_end,
            sample_rate,
            pitch_correction,
            audio_data: vec![0.0_f32; 100],
        }
    }

    /// Builds a default VoiceParameters with no generator overrides.
    fn default_voice_params(sample: BasicSample) -> VoiceParameters {
        VoiceParameters {
            generators: default_generators(),
            modulators: vec![],
            sample,
        }
    }

    // --- root_key ---

    #[test]
    fn test_root_key_uses_sample_original_key_by_default() {
        // overridingRootKey default is -1, so sample.original_key should be used.
        let vp = default_voice_params(make_sample(60, 0, 99, 44_100.0, 0.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.root_key, 60);
    }

    #[test]
    fn test_root_key_overridden_by_generator() {
        let mut gens = default_generators();
        gens[gt::OVERRIDING_ROOT_KEY as usize] = 48;
        let vp = VoiceParameters {
            generators: gens,
            modulators: vec![],
            sample: make_sample(60, 0, 99, 44_100.0, 0.0),
        };
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.root_key, 48);
    }

    // --- target_key ---

    #[test]
    fn test_target_key_uses_midi_note_by_default() {
        // keyNum default is -1, so midiNote should be used.
        let vp = default_voice_params(make_sample(60, 0, 99, 44_100.0, 0.0));
        let cv = CachedVoice::new(vp, 64, 100, 44_100.0);
        assert_eq!(cv.target_key, 64);
    }

    #[test]
    fn test_target_key_overridden_by_generator() {
        let mut gens = default_generators();
        gens[gt::KEY_NUM as usize] = 72;
        let vp = VoiceParameters {
            generators: gens,
            modulators: vec![],
            sample: make_sample(60, 0, 99, 44_100.0, 0.0),
        };
        let cv = CachedVoice::new(vp, 64, 100, 44_100.0);
        assert_eq!(cv.target_key, 72);
    }

    // --- velocity ---

    #[test]
    fn test_velocity_uses_input_by_default() {
        // velocity generator default is -1, so input velocity should be used.
        let vp = default_voice_params(make_sample(60, 0, 99, 44_100.0, 0.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.velocity, 100);
    }

    #[test]
    fn test_velocity_overridden_by_generator() {
        let mut gens = default_generators();
        gens[gt::VELOCITY as usize] = 80;
        let vp = VoiceParameters {
            generators: gens,
            modulators: vec![],
            sample: make_sample(60, 0, 99, 44_100.0, 0.0),
        };
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.velocity, 80);
    }

    // --- exclusive_class ---

    #[test]
    fn test_exclusive_class_default_is_zero() {
        let vp = default_voice_params(make_sample(60, 0, 99, 44_100.0, 0.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.exclusive_class, 0);
    }

    #[test]
    fn test_exclusive_class_from_generator() {
        let mut gens = default_generators();
        gens[gt::EXCLUSIVE_CLASS as usize] = 5;
        let vp = VoiceParameters {
            generators: gens,
            modulators: vec![],
            sample: make_sample(60, 0, 99, 44_100.0, 0.0),
        };
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.exclusive_class, 5);
    }

    // --- loop points ---

    #[test]
    fn test_loop_points_from_sample() {
        let vp = default_voice_params(make_sample(60, 100, 500, 44_100.0, 0.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.loop_start, 100);
        assert_eq!(cv.loop_end, 500);
    }

    // --- playback_step ---

    #[test]
    fn test_playback_step_matching_rates_no_correction() {
        // sample_rate == playback rate, no pitch correction → step == 1.0
        let vp = default_voice_params(make_sample(60, 0, 99, 44_100.0, 0.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert!((cv.playback_step - 1.0).abs() < 1e-9);
    }

    #[test]
    fn test_playback_step_half_sample_rate() {
        // 22050 / 44100 = 0.5, no pitch correction → step == 0.5
        let vp = default_voice_params(make_sample(60, 0, 99, 22_050.0, 0.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert!((cv.playback_step - 0.5).abs() < 1e-9);
    }

    #[test]
    fn test_playback_step_1200_cents_pitch_correction() {
        // 1200 cents == 1 octave == factor of 2
        let vp = default_voice_params(make_sample(60, 0, 99, 44_100.0, 1200.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert!((cv.playback_step - 2.0).abs() < 1e-9);
    }

    #[test]
    fn test_playback_step_negative_pitch_correction() {
        // -1200 cents → factor of 0.5
        let vp = default_voice_params(make_sample(60, 0, 99, 44_100.0, -1200.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert!((cv.playback_step - 0.5).abs() < 1e-9);
    }

    // --- modulators ---

    #[test]
    fn test_modulators_on_unmodulated_generators_are_ignored() {
        use crate::soundbank::basic_soundbank::modulator::DecodedModulator;
        let vp = VoiceParameters {
            generators: default_generators(),
            modulators: vec![
                DecodedModulator::new(0x0081, 0, gt::SAMPLE_MODES, 1.0, 0),
                DecodedModulator::new(0x0081, 0, gt::PAN, 1.0, 0),
            ],
            sample: make_sample(60, 0, 99, 44_100.0, 0.0),
        };
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.modulators.len(), 1);
        assert_eq!(cv.modulators[0].destination, gt::PAN);
    }

    // --- sample_data ---

    #[test]
    fn test_sample_data_is_copied_from_basic_sample() {
        let audio_data = vec![0.1_f32, 0.2, 0.3];
        let sample = BasicSample {
            original_key: 60,
            loop_start: 0,
            loop_end: 2,
            sample_rate: 44_100.0,
            pitch_correction: 0.0,
            audio_data: audio_data.clone(),
        };
        let vp = default_voice_params(sample);
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.sample_data, Some(audio_data));
    }

    #[test]
    fn test_silent_samples_have_no_data() {
        assert!(playable_audio(44_100.0, None).is_none());
        assert!(playable_audio(44_100.0, Some(&vec![0.0])).is_none());
        assert!(playable_audio(0.0, Some(&vec![0.0; 2])).is_none());
        assert!(playable_audio(44_100.0, Some(&vec![0.0; 2])).is_some());
    }

    // --- generators and modulators ownership ---

    #[test]
    fn test_generators_are_stored() {
        let gens = default_generators();
        let gens_expected = gens.clone();
        let vp = VoiceParameters {
            generators: gens,
            modulators: vec![],
            sample: make_sample(60, 0, 99, 44_100.0, 0.0),
        };
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.generators, gens_expected);
    }

    #[test]
    fn test_modulators_count_is_preserved() {
        let mods = vec![Modulator::default(), Modulator::default()];
        let vp = VoiceParameters {
            generators: default_generators(),
            modulators: mods,
            sample: make_sample(60, 0, 99, 44_100.0, 0.0),
        };
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert_eq!(cv.modulators.len(), 2);
    }

    #[test]
    fn test_empty_modulators() {
        let vp = default_voice_params(make_sample(60, 0, 99, 44_100.0, 0.0));
        let cv = CachedVoice::new(vp, 60, 100, 44_100.0);
        assert!(cv.modulators.is_empty());
    }
}
