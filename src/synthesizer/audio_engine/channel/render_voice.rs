//! Renders a single voice into the channel's voice send buffers.
//! Ported from: src/synthesizer/audio_engine/channel/render_voice.ts
//!
//! Voices do not write to the master output. Each voice is summed into a mono f64 `VoiceSendBuffer` shared by the voices of the
//! channel with the same pan index and send levels; `mix_voice_send_buffer` then pans it
//! into the channel output (`output_left/right`, f64) and the effect sends once per block.
//! The processor mixes the channel outputs into the master output.
//!
//! In TS `renderVoice` reaches the processor through `this.synthCore`. A Rust channel does
//! not hold a reference to the processor, so the processor passes the state renderVoice
//! reads as a `RenderVoiceContext`.
use std::sync::OnceLock;

use crate::midi::enums::midi_controllers;
use crate::soundbank::basic_soundbank::generator_types::generator_types as gt;
use crate::synthesizer::audio_engine::channel::controller_matrix::{
    MATRIX_CHANNEL_ROW, MATRIX_DESTINATION_COUNT, MatrixSystem,
};
use crate::synthesizer::audio_engine::channel::enums::matrix_destinations as md;
use crate::synthesizer::audio_engine::channel::midi_channel::MidiChannel;
use crate::synthesizer::audio_engine::synth_constants::GS_SENDS_GAIN;
use crate::synthesizer::audio_engine::voice::unit_converter::{
    abs_cents_to_hz, cb_attenuation_to_gain, cb_attenuation_to_gain_f64,
};
use crate::synthesizer::audio_engine::voice::voice::Voice;

const TWO_PI: f64 = std::f64::consts::PI * 2.0;

const HALF_PI: f64 = std::f64::consts::PI / 2.0;

/// The maximum number of voice send buffers per channel.
/// Voices that don't fit are mixed directly in renderVoice() with the shared processor buffer.
/// Equivalent to: MAX_VOICE_SEND_BUFFERS
const MAX_VOICE_SEND_BUFFERS: usize = 16;

const MIN_PAN: i32 = -500;
const MAX_PAN: i32 = 500;
const PAN_RESOLUTION: i32 = MAX_PAN - MIN_PAN; // 1000

/// Pan lookup tables (Float32Array in TS): (left, right).
static PAN_TABLES: OnceLock<([f32; 1001], [f32; 1001])> = OnceLock::new();

fn pan_tables() -> &'static ([f32; 1001], [f32; 1001]) {
    PAN_TABLES.get_or_init(|| {
        let mut left = [0f32; 1001];
        let mut right = [0f32; 1001];
        for pan in MIN_PAN..=MAX_PAN {
            // Clamp to 0-1
            let real_pan = (pan - MIN_PAN) as f64 / PAN_RESOLUTION as f64;
            let table_index = (pan - MIN_PAN) as usize;
            left[table_index] = (HALF_PI * real_pan).cos() as f32;
            right[table_index] = (HALF_PI * real_pan).sin() as f32;
        }
        (left, right)
    })
}

/// The resonance gain reduction 10^(-q / 400) for every initialFilterQ (0 to 960 cB, always whole).
/// Equivalent to: resonanceGainTable (Float32Array of 961)
static RESONANCE_GAIN_TABLE: OnceLock<[f32; 961]> = OnceLock::new();

fn resonance_gain_table() -> &'static [f32; 961] {
    RESONANCE_GAIN_TABLE.get_or_init(|| {
        let mut table = [0f32; 961];
        for (q, e) in table.iter_mut().enumerate() {
            *e = 10f64.powf(-(q as f64) / 400.0) as f32;
        }
        table
    })
}

/// A mono sum of the voices of a channel that share the pan and the effect send levels.
/// This allows to group voices and have them mixed only once, where the group is then
/// mixed with sends, which is faster.
/// Equivalent to: class VoiceSendBuffer
pub struct VoiceSendBuffer {
    /// The summed voice audio, with the output gain applied (Float64Array).
    pub buffer: Vec<f64>,
    /// The pan table index.
    pub pan_index: usize,
    /// The reverb send level. (0-1)
    pub reverb: f64,
    /// The chorus send level. (0-1)
    pub chorus: f64,
    /// The GS delay or XG variation send level. (0-1)
    pub variation: f64,
}

impl VoiceSendBuffer {
    pub fn new(buffer_size: usize) -> Self {
        Self {
            buffer: vec![0.0; buffer_size],
            pan_index: 0,
            reverb: 0.0,
            chorus: 0.0,
            variation: 0.0,
        }
    }
}

/// The processor's effect send buffers (Float64Array), filled by `mix_voice_send_buffer`.
/// GS effects are mono, XG effects have stereo inputs.
pub struct EffectSends<'a> {
    pub gs_reverb_send: &'a mut [f64],
    pub gs_chorus_send: &'a mut [f64],
    pub gs_delay_send: &'a mut [f64],
    pub xg_reverb_send_l: &'a mut [f64],
    pub xg_reverb_send_r: &'a mut [f64],
    pub xg_chorus_send_l: &'a mut [f64],
    pub xg_chorus_send_r: &'a mut [f64],
    pub xg_variation_send_l: &'a mut [f64],
    pub xg_variation_send_r: &'a mut [f64],
}

/// Processor state read by `render_voice` (TS: `this.synthCore.*`).
pub struct RenderVoiceContext<'a> {
    /// Equivalent to: core.sampleRate
    pub sample_rate: f64,
    /// Equivalent to: core.maxBufferSize
    pub max_buffer_size: usize,
    /// Equivalent to: core.tunings
    pub tunings: &'a [f32],
    /// Equivalent to: core.panSmoothingFactor
    pub pan_smoothing_factor: f64,
    /// Equivalent to: systemParameters.effectsEnabled
    pub effects_enabled: bool,
    /// Equivalent to: systemParameters.reverbGain
    pub reverb_gain: f64,
    /// Equivalent to: systemParameters.chorusGain
    pub chorus_gain: f64,
    /// Equivalent to: systemParameters.gsDelayGain
    pub gs_delay_gain: f64,
    /// Equivalent to: systemParameters.xgVariationGain
    pub xg_variation_gain: f64,
    /// Equivalent to: systemParameters.customVibrato
    pub custom_vibrato: bool,
    /// Equivalent to: core.midiParameters.system === "xg"
    pub is_xg: bool,
    /// Equivalent to: core.xgVariationBlock.insertionMode
    pub xg_variation_insertion_mode: bool,
    /// Equivalent to: core.gsDelayActive
    pub gs_delay_active: bool,
    /// Equivalent to: core.gsInsertionActive
    pub gs_insertion_active: bool,
    /// The voice buffer (Float64Array).
    /// Equivalent to: core.voiceBuffer
    pub voice_buffer: &'a mut [f64],
    /// Equivalent to: core.sharedVoiceSendBuffer
    pub shared_voice_send_buffer: &'a mut VoiceSendBuffer,
    /// Equivalent to: core.gsReverbSend etc.
    pub sends: EffectSends<'a>,
}

/// Where the voice is summed into.
enum SendTarget {
    /// One of `channel.voice_send_buffers`.
    Channel(usize),
    /// `core.sharedVoiceSendBuffer`, mixed at the end of `render_voice`.
    Shared,
}

/// Computes the LFO value for the given phase.
/// All waveforms are at zero and rising at the default start phase of 0.25.
/// `phase`: the LFO phase, from 0 to 1. `waveform`: 0 for triangle, 1 for sawtooth, 2 for sine, 3 for square.
/// Returns the LFO value, from -1 to 1.
/// Equivalent to: getLfoValue(phase, waveform)
fn get_lfo_value(phase: f64, waveform: i16) -> f64 {
    if waveform == 3 {
        // Square, high for the first half of the cycle from the default start
        return if (0.25..0.75).contains(&phase) { 1.0 } else { -1.0 };
    }
    if waveform == 2 {
        // Sine
        return (TWO_PI * (phase - 0.25)).sin();
    }
    if waveform == 1 {
        // Rising sawtooth
        let p = phase + 0.25;
        return 2.0 * (if p >= 1.0 { p - 1.0 } else { p }) - 1.0;
    }
    // Triangle
    1.0 - 4.0 * (phase - 0.5).abs()
}

impl MidiChannel {
    /// Renders a voice into one of the channel's voice send buffers,
    /// which are later mixed into the stereo output and the effect sends.
    /// `sample_count` is the number of samples to render (the buffers are 0-based, so no offset is needed).
    /// Equivalent to: renderVoice(voice, timeNow, sampleCount)
    pub fn render_voice(
        &mut self,
        voice: &mut Voice,
        time_now: f64,
        sample_count: usize,
        core: &mut RenderVoiceContext,
    ) {
        // Delayed voice start (SFe): nothing runs until the voice starts
        if time_now < voice.start_time {
            return;
        }
        // Check if release
        if !voice.is_in_release && time_now >= voice.release_start_time {
            // Release the voice here
            voice.is_in_release = true;
            if voice.vol_env.start_release(&voice.modulated_generators, voice.override_release_vol_env) {
                voice.is_active = false;
            }
            voice.mod_env.start_release(&voice.modulated_generators);
            voice.mod_env2.start_release(&voice.modulated_generators);

            // Looping mode 3
            if voice.looping_mode == 3 {
                voice.wavetable_mut().is_looping = false;
            }
        }

        // Important sanity check, as we may disable the voice now
        // Testcase: mono mode with chords
        if !voice.is_active {
            return;
        }

        let sample_rate = core.sample_rate;
        let modulated = voice.modulated_generators;

        // CALCULATION START
        // TUNING
        let mut target_key = voice.target_key;
        // Calculate tuning
        let mut cents = voice.pitch_offset // Voice pitch offset
            + modulated[gt::FINE_TUNE as usize] as f64 // Soundfont fine tune
            + self.channel_octave_tuning[target_key as usize] as f64 // MTS octave tuning
            + self.current_tuning(); // Channel tuning
        let mut semitones = modulated[gt::COARSE_TUNE as usize] as f64; // Soundfont coarse tuning

        // MIDI Tuning Standard
        // Use `midiNote` here since it was used for selecting the preset if tuning was active
        // The preset can be gone while voices play (a removed bank),
        // But the patch is always there for us!
        let program = self.preset.as_ref().map_or(self.patch.program, |p| p.program);
        let tuning = core.tunings[program as usize * 128 + voice.midi_note as usize];
        if tuning != -1.0 {
            // Tuning is encoded as float
            // For example: 60.56 means key 60 and 56 cents (or 0.56 semitones)
            // Override key
            let tuning = tuning as f64;
            target_key = tuning.trunc() as i16;
            // Add microtonal tuning
            semitones += tuning - target_key as f64;
        }

        // Portamento
        if voice.portamento_from_key > -1 {
            // 0 to 1
            let elapsed = ((time_now - voice.start_time) / voice.portamento_duration).min(1.0);
            let diff = target_key as f64 - voice.portamento_from_key as f64;
            // Zero progress means the pitch being in fromKey, full progress means the normal pitch
            semitones -= diff * (1.0 - elapsed);
        }

        // Calculate tuning by key using soundfont's scale tuning
        cents += (target_key - voice.root_key) as f64 * modulated[gt::SCALE_TUNING as usize] as f64;

        // Low pass excursion with LFO and mod envelope
        let mut lowpass_excursion = 0.0f64;
        let mut volume_excursion_centibels = 0.0f64;
        let mut voice_gain = voice.gain_modifier;
        // Linear tremolo terms (SFe and the GS matrix), clamped once below
        let mut tremolo = 0.0f64;

        // Gain (SFe), positive is louder
        let gain_cb = modulated[gt::GAIN as usize];
        if gain_cb != 0 {
            voice_gain *= cb_attenuation_to_gain(-(gain_cb as i32));
        }
        // The filter's gain reduction of half the resonance, from initialFilterQ only (0 to 960 cB).
        // FilterQOffset changes the Q but not the level (SFe 4.0, section 7.1.1)
        let q_cb = modulated[gt::INITIAL_FILTER_Q as usize];
        if q_cb != 0 {
            voice_gain *= resonance_gain_table()[q_cb as usize] as f64;
        }

        // Controller matrix (GS / XG)
        let matrix = &self.matrix;
        let matrix_active = matrix.active;
        let is_xg_matrix = matrix.system == MatrixSystem::Xg;
        let m_out = &matrix.outputs;
        let mut m_row = MATRIX_CHANNEL_ROW;
        if matrix_active {
            if matrix.per_note_rows
                || (matrix.poly_pressure_active && self.poly_pressures[voice.midi_note as usize] > 0)
            {
                m_row = voice.midi_note as usize * MATRIX_DESTINATION_COUNT;
            }
            cents += m_out[m_row + md::PITCH];
            lowpass_excursion += m_out[m_row + md::CUTOFF];
            let amp = m_out[m_row + md::AMPLITUDE];
            if amp != 0.0 {
                if is_xg_matrix {
                    // XG works in decibels: -100 % is -96 dB, +100 % is +6 dB
                    volume_excursion_centibels -= if amp < 0.0 { amp * 960.0 } else { amp * 60.0 };
                } else {
                    // GS works on the amplitude: -100 % is silence, +100 % twice the level
                    voice_gain *= (1.0 + amp).max(0.0);
                }
            }
        }

        // Vibrato LFO (GS LFO1, XG LFO (the only one))
        // GS and XG run the oscillator from note on. The patch's delay and fade only hold back its own depths,
        // The controller (matrix) depths play at full strength from the start.
        let matrix_vib = matrix_active && matrix.lfo1_active;
        let vib_started = time_now >= voice.vib_lfo_start_time;
        if vib_started || matrix_vib {
            let vib_pitch_depth = modulated[gt::VIB_LFO_TO_PITCH as usize] as f64;
            let vib_vol_depth = modulated[gt::VIB_LFO_TO_VOLUME as usize] as f64;
            let vib_filter_depth = modulated[gt::VIB_LFO_TO_FILTER_FC as usize] as f64;
            let vib_amplitude_depth = modulated[gt::VIB_LFO_TO_AMPLITUDE as usize] as f64;
            if matrix_vib
                || vib_pitch_depth != 0.0
                || vib_vol_depth != 0.0
                || vib_filter_depth != 0.0
                || vib_amplitude_depth != 0.0
            {
                let mut vib_freq_hz = abs_cents_to_hz(modulated[gt::FREQ_VIB_LFO as usize] as i32);
                if matrix_active {
                    vib_freq_hz += m_out[m_row + md::LFO1_RATE];
                }
                // At or below 0 Hz the LFO stands still
                vib_freq_hz = vib_freq_hz.max(0.0);
                let waveform = modulated[gt::VIB_LFO_WAVEFORM as usize];
                let mut vib_lfo_value;
                if vib_started {
                    vib_lfo_value = get_lfo_value(voice.vib_lfo_phase, waveform);
                    voice.vib_lfo_phase += (vib_freq_hz * sample_count as f64) / sample_rate;
                    if voice.vib_lfo_phase >= 1.0 {
                        voice.vib_lfo_phase -= 1.0;
                    }
                } else {
                    // Still in the patch's delay: run back from the phase the patch's LFO starts at
                    let mut phase =
                        voice.vib_lfo_phase - vib_freq_hz * (voice.vib_lfo_start_time - time_now);
                    phase -= phase.floor();
                    vib_lfo_value = get_lfo_value(phase, waveform);
                }
                if matrix_vib {
                    cents += vib_lfo_value * m_out[m_row + md::LFO1_PITCH];
                    lowpass_excursion += vib_lfo_value * m_out[m_row + md::LFO1_FILTER];
                    let a = m_out[m_row + md::LFO1_AMPLITUDE];
                    // XG: a swing in decibels from the level down (100 % reaches -96 dB), GS: linear
                    if is_xg_matrix {
                        volume_excursion_centibels += (a * 960.0 * (1.0 - vib_lfo_value)) / 2.0;
                    } else {
                        tremolo += vib_lfo_value * a;
                    }
                }
                if vib_started {
                    // Fade in (SFe)
                    if voice.vib_lfo_fade > 0.0 {
                        let fade = (time_now - voice.vib_lfo_start_time) / voice.vib_lfo_fade;
                        if fade < 1.0 {
                            vib_lfo_value *= fade;
                        }
                    }
                    cents += vib_lfo_value * vib_pitch_depth;
                    // Low pass frequency
                    lowpass_excursion += vib_lfo_value * vib_filter_depth;
                    // Vol env volume offset
                    // Negate the lfo value because audigy starts with increase rather than decrease
                    volume_excursion_centibels += -vib_lfo_value * vib_vol_depth;
                    // Amplitude depth (SFe)
                    tremolo += vib_lfo_value * (vib_amplitude_depth / 1000.0);
                }
            }
        }

        // Mod LFO (GS LFO2), same as above
        let matrix_mod = matrix_active && matrix.lfo2_active;
        let mod_started = time_now >= voice.mod_lfo_start_time;
        if mod_started || matrix_mod {
            let mod_pitch_depth = modulated[gt::MOD_LFO_TO_PITCH as usize] as f64;
            let mod_vol_depth = modulated[gt::MOD_LFO_TO_VOLUME as usize] as f64;
            let mod_filter_depth = modulated[gt::MOD_LFO_TO_FILTER_FC as usize] as f64;
            let mod_amplitude_depth = modulated[gt::MOD_LFO_TO_AMPLITUDE as usize] as f64;
            // Don't compute mod lfo unless necessary
            if matrix_mod
                || mod_pitch_depth != 0.0
                || mod_filter_depth != 0.0
                || mod_vol_depth != 0.0
                || mod_amplitude_depth != 0.0
            {
                let mut mod_freq_hz = abs_cents_to_hz(modulated[gt::FREQ_MOD_LFO as usize] as i32);
                if matrix_active {
                    mod_freq_hz += m_out[m_row + md::LFO2_RATE];
                }
                mod_freq_hz = mod_freq_hz.max(0.0);
                let waveform = modulated[gt::MOD_LFO_WAVEFORM as usize];
                let mut mod_lfo_value;
                if mod_started {
                    mod_lfo_value = get_lfo_value(voice.mod_lfo_phase, waveform);
                    voice.mod_lfo_phase += (mod_freq_hz * sample_count as f64) / sample_rate;
                    if voice.mod_lfo_phase >= 1.0 {
                        voice.mod_lfo_phase -= 1.0;
                    }
                } else {
                    let mut phase =
                        voice.mod_lfo_phase - mod_freq_hz * (voice.mod_lfo_start_time - time_now);
                    phase -= phase.floor();
                    mod_lfo_value = get_lfo_value(phase, waveform);
                }
                if matrix_mod {
                    cents += mod_lfo_value * m_out[m_row + md::LFO2_PITCH];
                    lowpass_excursion += mod_lfo_value * m_out[m_row + md::LFO2_FILTER];
                    tremolo += mod_lfo_value * m_out[m_row + md::LFO2_AMPLITUDE];
                }
                if mod_started {
                    // Fade in (SFe)
                    if voice.mod_lfo_fade > 0.0 {
                        let fade = (time_now - voice.mod_lfo_start_time) / voice.mod_lfo_fade;
                        if fade < 1.0 {
                            mod_lfo_value *= fade;
                        }
                    }
                    cents += mod_lfo_value * mod_pitch_depth;
                    // Low pass frequency
                    lowpass_excursion += mod_lfo_value * mod_filter_depth;
                    // Vol env volume offset
                    // Negate the lfo value because audigy starts with increase rather than decrease
                    volume_excursion_centibels += -mod_lfo_value * mod_vol_depth;
                    // Amplitude depth (SFe)
                    tremolo += mod_lfo_value * (mod_amplitude_depth / 1000.0);
                }
            }
        }

        // One clamp for all linear amplitude modulation
        if tremolo != 0.0 {
            voice_gain *= (1.0 + tremolo).clamp(0.0, 2.0);
        }

        // Channel vibrato (custom vibrato)
        // TODO: Replace this with proper GS vibrato someday
        if core.custom_vibrato
            && self.midi_controllers[midi_controllers::MODULATION_WHEEL as usize] == 0
            && self.channel_vibrato.depth > 0.0
        {
            // Inlined LFO from 4.2.0
            let vib_start = voice.start_time + self.channel_vibrato.delay;
            if time_now >= vib_start {
                let elapsed = time_now - vib_start;

                // 2pif t gives a full sine cycle at the specified frequency
                cents += (TWO_PI * self.channel_vibrato.rate * elapsed).sin()
                    * self.channel_vibrato.depth;
            }
        }

        // Mod env
        let mod_env_pitch_depth = modulated[gt::MOD_ENV_TO_PITCH as usize];
        let mod_env_filter_depth = modulated[gt::MOD_ENV_TO_FILTER_FC as usize];
        // Don't compute mod env unless necessary
        if mod_env_filter_depth != 0 || mod_env_pitch_depth != 0 {
            let mod_env = voice.mod_env.process(voice.release_start_time, time_now);
            // Apply values
            lowpass_excursion += mod_env * mod_env_filter_depth as f64;
            cents += mod_env * mod_env_pitch_depth as f64;
        }

        // Second mod env (SFe)
        let mod_env2_pitch_depth = modulated[gt::MOD_ENV2_TO_PITCH as usize];
        let mod_env2_filter_depth = modulated[gt::MOD_ENV2_TO_FILTER_FC as usize];
        if mod_env2_filter_depth != 0 || mod_env2_pitch_depth != 0 {
            let mod_env2 = voice.mod_env2.process(voice.release_start_time, time_now);
            lowpass_excursion += mod_env2 * mod_env2_filter_depth as f64;
            cents += mod_env2 * mod_env2_pitch_depth as f64;
        }

        // Finally, calculate the playback rate
        let cents_total = cents + semitones * 100.0;
        let cents_rounded = cents_total as i32;
        // Round for testing if equal,
        // But let's allow sub-microtonal tunings, because why not? :-)
        if cents_rounded != voice.tuning_cents as i32 {
            voice.tuning_cents = cents_rounded as f64;
            voice.tuning_ratio = 2f64.powf(cents_total / 1200.0);
        }

        // Gain target
        let gain_target = cb_attenuation_to_gain(modulated[gt::INITIAL_ATTENUATION as usize] as i32)
            * cb_attenuation_to_gain_f64(volume_excursion_centibels);

        // Looping mode 2: start on release. process only volEnv
        if voice.looping_mode == 2 && !voice.is_in_release {
            voice.is_active = voice.vol_env.process(sample_count, gain_target);
            return;
        }

        // SYNTHESIS
        let buffer = &mut *core.voice_buffer;
        // Wave table oscillator
        let tuning_ratio = voice.tuning_ratio;
        voice.is_active = voice.wavetable_mut().process(sample_count, tuning_ratio, buffer);

        // Vol env (output gain calculation)
        // Get the previous value
        let mut gain = voice.vol_env.output_gain;
        // Compute the new value
        let env_active = voice.vol_env.process(sample_count, gain_target);
        if voice.vol_env.starts_at_peak {
            // No delay and no attack: start the first block at the peak instead of ramping up from silence
            gain = voice.vol_env.output_gain;
            voice.vol_env.starts_at_peak = false;
        }

        // Note, we do not use &&= as it short-circuits!
        // And we don't do = either as wavetable might've marked it as inactive (end of sample)
        voice.is_active = voice.is_active && env_active;

        // Pan
        let pan = if voice.override_pan != 0.0 {
            voice.override_pan
        } else {
            // Smooth out pan to prevent clicking
            voice.current_pan +=
                (modulated[gt::PAN as usize] as f64 - voice.current_pan) * core.pan_smoothing_factor;
            voice.current_pan
        };

        let output_gain = self.current_gain() * voice_gain;
        let pan_index = ((pan + self.current_pan()).clamp(-500.0, 500.0) + 500.0) as i32 as usize;

        // Do not send to effects if:
        // - Either effects are disabled
        // - Or insertion is active on this channel (Insertion takes over the voice data)
        // - Or the channel is assigned to an XG insertion effect.
        // XG ignores per-drum sends when insertion is enabled, and only the post-insertion
        // (global) audio is sent (so whole drum audio, even if send is 0 for a specific drum)
        // Send levels, relative to the voice's output gain (0-1)
        let mut reverb_level = 0.0;
        let mut chorus_level = 0.0;
        let mut variation_level = 0.0;
        if core.effects_enabled
            && !(self.midi_parameters.efx_assign && core.gs_insertion_active)
            && !self.xg_insertion_assigned
        {
            let reverb_send = modulated[gt::REVERB_EFFECTS_SEND as usize] as f64 * voice.reverb_gain;
            let chorus_send = modulated[gt::CHORUS_EFFECTS_SEND as usize] as f64 * voice.chorus_gain;
            if reverb_send > 0.0 {
                reverb_level = core.reverb_gain * (reverb_send / 1000.0);
            }
            if chorus_send > 0.0 {
                chorus_level = core.chorus_gain * (chorus_send / 1000.0);
            }

            // XG variation send is system-only, in insertion mode the send does nothing.
            let is_xg = core.is_xg;
            if !is_xg || !core.xg_variation_insertion_mode {
                let variation_send =
                    modulated[gt::VARIATION_EFFECTS_SEND as usize] as f64 * voice.variation_gain;
                if variation_send > 0.0 {
                    variation_level = (variation_send / 1000.0)
                        * if is_xg { core.xg_variation_gain } else { core.gs_delay_gain };
                    // The GS delay runs from its first use until a reset.
                    // A zone can send without CC 94 (variationEffectsSend), so the voice turns it on
                    if !is_xg {
                        core.gs_delay_active = true;
                    }
                }
            }
        }

        // Voices sharing the pan and the send levels are summed into one mono buffer,
        // which is mixed into the channel output
        // and the effect sends once per block.
        // This way, each voice only performs a single mixing loop, which is faster.
        // Then output gain is applied together with the volume envelope.

        // Find a free voice send buffer
        let mut target: Option<SendTarget> = None;
        let count = self.voice_send_buffer_count;
        for i in 0..count {
            let send_buffer = &self.voice_send_buffers[i];
            if send_buffer.pan_index == pan_index
                && send_buffer.reverb == reverb_level
                && send_buffer.chorus == chorus_level
                && send_buffer.variation == variation_level
            {
                // Found a match
                target = Some(SendTarget::Channel(i));
                break;
            }
        }
        let target = match target {
            Some(t) => t,
            None => {
                let t = if count < self.voice_send_buffers.len() {
                    // Use the free one
                    self.voice_send_buffer_count += 1;
                    SendTarget::Channel(count)
                } else if count < MAX_VOICE_SEND_BUFFERS {
                    // Create a new one
                    self.voice_send_buffers
                        .push(VoiceSendBuffer::new(core.max_buffer_size));
                    self.voice_send_buffer_count += 1;
                    SendTarget::Channel(count)
                } else {
                    // Nothing found, use synth's temporary buffer
                    SendTarget::Shared
                };
                let send_buffer = match t {
                    SendTarget::Channel(i) => &mut self.voice_send_buffers[i],
                    SendTarget::Shared => &mut *core.shared_voice_send_buffer,
                };
                send_buffer.pan_index = pan_index;
                send_buffer.reverb = reverb_level;
                send_buffer.chorus = chorus_level;
                send_buffer.variation = variation_level;
                t
            }
        };

        let out: &mut [f64] = match target {
            SendTarget::Channel(i) => &mut self.voice_send_buffers[i].buffer,
            SendTarget::Shared => &mut core.shared_voice_send_buffer.buffer,
        };
        let buffer = &*core.voice_buffer;
        gain *= output_gain;
        // Calculate increase
        let gain_inc = (voice.vol_env.output_gain * output_gain - gain) / sample_count as f64;

        // Voice filter and gain (inlined for performance, confirmed with Node.js)
        {
            let f = &mut voice.filter;
            let initial_fc = modulated[gt::INITIAL_FILTER_FC as usize] as f64;

            if f.initialized {
                // Note:
                // We only smooth out the initialFc part,
                // the modulation envelope and LFO excursions are not smoothed.
                let step = f.smoothing_step;
                // Only the audible part of a change takes time. The rest of the sum is kept,
                // Since an envelope or an LFO can bring it back into range
                let low = 1500.0 - lowpass_excursion;
                let high = 13_500.0f64.min(modulated[gt::MAX_FILTER_FC as usize] as f64) - lowpass_excursion;
                let from = low.max(high.min(f.current_initial_fc));
                let to = low.max(high.min(initial_fc));
                f.current_initial_fc = if (to - from).abs() <= step {
                    initial_fc
                } else {
                    from + if to > from { step } else { -step }
                };
            } else {
                // Filter initialization, set the current fc to target
                f.initialized = true;
                f.current_initial_fc = initial_fc;
            }

            // The final cutoff for this calculation
            let mut target_cutoff = f.current_initial_fc + lowpass_excursion;
            // Cutoff ceiling (SFe), 13500 means no ceiling
            let max_cutoff = modulated[gt::MAX_FILTER_FC as usize] as f64;
            if max_cutoff < 13_500.0 && target_cutoff > max_cutoff {
                target_cutoff = max_cutoff;
            }
            // SF2 resonance plus the SFe offset, both already clamped to their own ranges
            let modulated_resonance =
                modulated[gt::INITIAL_FILTER_Q as usize] + modulated[gt::FILTER_Q_OFFSET as usize];
            // SFe filter type, 0 is the SF2 lowpass
            let filter_type = modulated[gt::FILTER_TYPE as usize] as u8;
            // Note:
            // the check for initialFC is because of the filter optimization
            // (if cents are the maximum then the filter is open)
            // filter cannot use this optimization if it's dynamic (see #53), and
            // the filter can only be dynamic if the initial filter is not open
            // Only the lowpass is neutral when open, the other types must always run
            if filter_type == 0
                && f.current_initial_fc > 13_499.0
                && target_cutoff > 13_499.0
                && modulated_resonance == 0
            {
                // We allow above 13500 at this point in time
                // Filter is open, apply gain
                for i in 0..sample_count {
                    out[i] += buffer[i] * gain;
                    gain += gain_inc;
                }
                // Continue from the last sample, so the filter doesn't click when an LFO or an envelope closes it at once.
                // A difference between the two last samples would grow into a thump at a low cutoff, so both are the same
                if sample_count > 0 {
                    let last = buffer[sample_count - 1];
                    f.x1 = last;
                    f.x2 = last;
                    f.y1 = last;
                    f.y2 = last;
                }
            } else {
                // Check if the frequency has changed. if so, calculate new coefficients
                if (f.last_target_cutoff - target_cutoff).abs() > 1.0
                    || f.resonance_cb != modulated_resonance
                    || f.filter_type != filter_type
                {
                    f.last_target_cutoff = target_cutoff;
                    f.resonance_cb = modulated_resonance;
                    f.filter_type = filter_type;
                    f.calculate_coefficients(target_cutoff);
                }

                // A cutoff that jumps in extreme ways can thump or get far too loud here.
                // We keep the last samples and not the states of a state variable filter,
                // because those burst when the resonance drops.

                // Filter the input
                // Initial filtering code was ported from meltysynth created by sinshu.
                let (a0, a1, a2, a3, a4) = (f.a0, f.a1, f.a2, f.a3, f.a4);
                let (mut x1, mut x2, mut y1, mut y2) = (f.x1, f.x2, f.y1, f.y2);
                // Two samples per iteration, the second one directly from y1:
                // f0 = p0 - a3 * y1, where p0 = a0 * in0 + a1 * x1 + a2 * x2 - a4 * y2
                // f1 = q1 - a3 * f0 - a4 * y1 = q1 - a3 * p0 + (a3 * a3 - a4) * y1
                let b3 = a3 * a3 - a4;
                let mut i = 0;
                while i + 1 < sample_count {
                    let in0 = buffer[i];
                    let in1 = buffer[i + 1];
                    let p0 = a0 * in0 + a1 * x1 + a2 * x2 - a4 * y2;
                    let q1 = a0 * in1 + a1 * in0 + a2 * x1;
                    let f0 = p0 - a3 * y1;
                    let f1 = q1 - a3 * p0 + b3 * y1;
                    x2 = in0;
                    x1 = in1;
                    y2 = f0;
                    y1 = f1;

                    // Apply filter and THEN gain
                    // Per SF2 spec apply order, also see
                    // https://github.com/FluidSynth/fluidsynth/issues/1427
                    out[i] += f0 * gain;
                    gain += gain_inc;
                    out[i + 1] += f1 * gain;
                    gain += gain_inc;
                    i += 2;
                }
                // Odd sample count, process the last sample
                if i < sample_count {
                    let input = buffer[i];
                    let filtered = a0 * input + a1 * x1 + a2 * x2 - a4 * y2 - a3 * y1;
                    x2 = x1;
                    x1 = input;
                    y2 = y1;
                    y1 = filtered;
                    out[i] += filtered * gain;
                }
                // The filter starts over before it reaches NaN, which would stay in the effects and break everything after it.
                // The limit is for the level after the gain, as loud samples and a high resonance can be far above 1 before it
                // TS: !(Math.abs(y1) * Math.max(gain, 1e-9) < 1000), where a NaN gain stays NaN
                let level = y1.abs() * if gain.is_nan() { gain } else { gain.max(1e-9) };
                if level.is_nan() || level >= 1000.0 {
                    x1 = 0.0;
                    x2 = 0.0;
                    y1 = 0.0;
                    y2 = 0.0;
                }
                f.x1 = x1;
                f.x2 = x2;
                f.y1 = y1;
                f.y2 = y2;
            }
        }

        // No buffer available.
        if let SendTarget::Shared = target {
            mix_voice_send_buffer(
                &mut self.output_left,
                &mut self.output_right,
                core.shared_voice_send_buffer,
                &mut core.sends,
                core.is_xg,
                sample_count,
            );
        }
    }

    /// Mixes all used voice send buffers of this channel, then marks them free.
    /// Equivalent to the per-channel loop in SpessaSynthProcessor.process:
    /// `for (i < c.voiceSendBufferCount) mixVoiceSendBuffer(c, c.voiceSendBuffers[i], ...)`
    pub fn mix_voice_send_buffers(
        &mut self,
        sends: &mut EffectSends,
        is_xg: bool,
        sample_count: usize,
    ) {
        if self.voice_send_buffer_count > 0 {
            for i in 0..self.voice_send_buffer_count {
                mix_voice_send_buffer(
                    &mut self.output_left,
                    &mut self.output_right,
                    &mut self.voice_send_buffers[i],
                    sends,
                    is_xg,
                    sample_count,
                );
            }
            self.voice_send_buffer_count = 0;
        }
    }
}

/// Mixes a voice send buffer into the channel output and the effect sends, then clears it.
/// Equivalent to: mixVoiceSendBuffer(channel, buffer, sampleCount)
pub fn mix_voice_send_buffer(
    output_left: &mut [f64],
    output_right: &mut [f64],
    buffer: &mut VoiceSendBuffer,
    sends: &mut EffectSends,
    is_xg: bool,
    sample_count: usize,
) {
    let (pan_table_left, pan_table_right) = pan_tables();
    let input = &mut buffer.buffer;
    let pan_left = pan_table_left[buffer.pan_index] as f64;
    let pan_right = pan_table_right[buffer.pan_index] as f64;
    for i in 0..sample_count {
        let s = input[i];
        output_left[i] += pan_left * s;
        output_right[i] += pan_right * s;
    }

    let (reverb, chorus, variation) = (buffer.reverb, buffer.chorus, buffer.variation);
    if is_xg {
        // XG effects have stereo inputs
        if reverb > 0.0 {
            send_to_stereo(
                input,
                sends.xg_reverb_send_l,
                sends.xg_reverb_send_r,
                reverb * pan_left,
                reverb * pan_right,
                sample_count,
            );
        }
        if chorus > 0.0 {
            send_to_stereo(
                input,
                sends.xg_chorus_send_l,
                sends.xg_chorus_send_r,
                chorus * pan_left,
                chorus * pan_right,
                sample_count,
            );
        }
        if variation > 0.0 {
            send_to_stereo(
                input,
                sends.xg_variation_send_l,
                sends.xg_variation_send_r,
                variation * pan_left,
                variation * pan_right,
                sample_count,
            );
        }
    } else {
        // GS effects are mono
        if reverb > 0.0 {
            send_to_mono(input, sends.gs_reverb_send, reverb * GS_SENDS_GAIN, sample_count);
        }
        if chorus > 0.0 {
            send_to_mono(input, sends.gs_chorus_send, chorus * GS_SENDS_GAIN, sample_count);
        }
        if variation > 0.0 {
            send_to_mono(input, sends.gs_delay_send, variation * GS_SENDS_GAIN, sample_count);
        }
    }
    input[..sample_count].fill(0.0);
}

/// Adds the voice audio to a mono effect send.
/// Equivalent to: sendToMono(input, output, gain, sampleCount)
fn send_to_mono(input: &[f64], output: &mut [f64], gain: f64, sample_count: usize) {
    for i in 0..sample_count {
        output[i] += gain * input[i];
    }
}

/// Adds the voice audio to a stereo effect send.
/// Equivalent to: sendToStereo(input, outputLeft, outputRight, gainLeft, gainRight, sampleCount)
fn send_to_stereo(
    input: &[f64],
    output_left: &mut [f64],
    output_right: &mut [f64],
    gain_left: f64,
    gain_right: f64,
    sample_count: usize,
) {
    for i in 0..sample_count {
        let s = input[i];
        output_left[i] += s * gain_left;
        output_right[i] += s * gain_right;
    }
}
