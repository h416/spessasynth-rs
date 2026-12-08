//! 2BAND EQ: the input EQ on its own.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/two_band_eq.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::{InputEQ, input_eq_ranges};

/// 2BAND EQ (`4D 00`): a stereo first order low and high shelf (the input EQ of the other types on its own), the
/// output is the EQ'd input in both connections.
/// Parameters: 1 low frequency (32 Hz-2 kHz), 2 low gain, 3 high frequency (500 Hz-16 kHz), 4 high gain.
pub struct XGTwoBandEQ {
    base: XGEffectBase,
    eq: InputEQ,
}

impl XGTwoBandEQ {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        // The XG specification's defaults have values for parameters 11-13 too, which the type does not use
        // They stay, so a snapshot of the defaults matches the specification's table
        let defaults = [28, 70, 46, 70, 0, 0, 0, 0, 0, 127, 34, 64, 10, 0, 0, 0];
        let ranges = input_eq_ranges(ranges(&[]), 0, None);
        let mut effect = Self {
            base: XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::None),
            eq: InputEQ::new(sample_rate, 0, None),
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGTwoBandEQ {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let eq = &mut self.eq;
        for i in 0..sample_count {
            output_left[i] = eq.process_left(input_left[i] as f64) as f32;
            output_right[i] = eq.process_right(input_right[i] as f64) as f32;
        }
    }

    fn clear(&mut self) {
        self.eq.clear();
    }

    fn update(&mut self) {
        self.eq.set(&self.base.parameters);
    }
}
