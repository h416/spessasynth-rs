//! The default implementation of the XG chorus block.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/chorus.ts

use super::dsp::enums::XGBlock;
use super::effect::DefaultXGEffect;
use super::system_effect::{DefaultXGSystemEffect, XGSystemEffectBlockSnapshot};

/// The first parameter (0-based) the MU2000's chorus block ignores. It takes parameters 1-9 and drops writes to 10-16
/// (Dry/Wet does not exist in the system connection), so a type there keeps its defaults for the input mode, the mid
/// band and the phase difference.
const IGNORED_PARAMETERS: i32 = 9;

/// A snapshot of the XG chorus block.
/// Equivalent to: interface XGChorusBlockSnapshot
/// (extends XGChorusParameter, XGSystemEffectBlockSnapshot)
#[derive(Clone, Debug, PartialEq)]
pub struct XGChorusBlockSnapshot {
    /// Equivalent to: XGSystemEffectBlockSnapshot
    pub system: XGSystemEffectBlockSnapshot,
    /// Equivalent to: sendToReverb
    pub send_to_reverb: i32,
}

/// The default implementation for XGChorusBlock.
///
/// The default type is CHORUS 1. Unknown types use the type with LSB 0, or NO EFFECT (silence) if that is missing too.
///
/// Equivalent to: class DefaultXGChorus
pub struct DefaultXGChorus {
    pub system: DefaultXGSystemEffect,
    /// The amount of chorus being sent to the reverb effect.
    /// 0 is none, 64 is -3 dB and 127 is +3 dB.
    pub send_to_reverb: i32,
}

impl DefaultXGChorus {
    /// Constructs a new default XG chorus processor.
    pub fn new(sample_rate: f64, max_buffer_size: usize) -> Self {
        Self {
            system: DefaultXGSystemEffect::new(DefaultXGEffect::new(
                XGBlock::Chorus,
                0x41_00,
                0x00_00,
                IGNORED_PARAMETERS,
                sample_rate,
                max_buffer_size,
            )),
            send_to_reverb: 0,
        }
    }

    pub fn reset(&mut self) {
        self.system.reset();
        self.send_to_reverb = 0;
    }

    pub fn get_snapshot(&self) -> XGChorusBlockSnapshot {
        XGChorusBlockSnapshot {
            system: self.system.get_snapshot(),
            send_to_reverb: self.send_to_reverb,
        }
    }

    pub fn apply_snapshot(&mut self, snapshot: &XGChorusBlockSnapshot) {
        self.system.apply_snapshot(&snapshot.system);
        self.send_to_reverb = snapshot.send_to_reverb;
    }

    /// Process the effect and **adds** it to the output.
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        reverb_left: &mut [f32],
        reverb_right: &mut [f32],
        start_index: usize,
        sample_count: usize,
    ) {
        self.system.effect.run(input_left, input_right, sample_count, false);
        self.system.mix_system_effect(output_left, output_right, start_index, sample_count);
        self.system
            .send_to_block(reverb_left, reverb_right, self.send_to_reverb, sample_count);
    }
}
