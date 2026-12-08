//! The default implementation of the XG reverb block.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/reverb.ts

use super::dsp::enums::XGBlock;
use super::dsp::xg_effect::PARAMETER_COUNT;
use super::effect::DefaultXGEffect;
use super::system_effect::{DefaultXGSystemEffect, XGSystemEffectBlockSnapshot};

/// The default implementation for XGReverbBlock.
///
/// The default type is HALL 1. Unknown types use the type with LSB 0, or NO EFFECT (silence) if that is missing too.
///
/// Equivalent to: class DefaultXGReverb
pub struct DefaultXGReverb {
    pub system: DefaultXGSystemEffect,
}

impl DefaultXGReverb {
    /// Constructs a new default XG reverb processor.
    pub fn new(sample_rate: f64, max_buffer_size: usize) -> Self {
        Self {
            system: DefaultXGSystemEffect::new(DefaultXGEffect::new(
                XGBlock::Reverb,
                0x01_00,
                0x00_00,
                PARAMETER_COUNT as i32,
                sample_rate,
                max_buffer_size,
            )),
        }
    }

    pub fn reset(&mut self) {
        self.system.reset();
    }

    pub fn get_snapshot(&self) -> XGSystemEffectBlockSnapshot {
        self.system.get_snapshot()
    }

    pub fn apply_snapshot(&mut self, snapshot: &XGSystemEffectBlockSnapshot) {
        self.system.apply_snapshot(snapshot);
    }

    /// Process the effect and **adds** it to the output.
    pub fn process(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        start_index: usize,
        sample_count: usize,
    ) {
        self.system.effect.run(input_left, input_right, sample_count, false);
        self.system.mix_system_effect(output_left, output_right, start_index, sample_count);
    }
}
