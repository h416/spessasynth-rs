//! THRU: the input unchanged.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/thru.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, XGEffect, XGEffectBase, ranges, xg_effect_base};

/// THRU (`40 00`, and `00 00` in the insertion blocks): the input unchanged. In the system connection the MU2000
/// returns it like any other type, so it is the input there too (the level reference of every system type).
pub struct XGThru {
    base: XGEffectBase,
}

impl XGThru {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let mut effect = Self {
            base: XGEffectBase::new(sample_rate, memory, block, [0; 16], ranges(&[]), XGMixLaw::None),
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGThru {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        output_left[..sample_count].copy_from_slice(&input_left[..sample_count]);
        output_right[..sample_count].copy_from_slice(&input_right[..sample_count]);
    }

    fn clear(&mut self) {
        // Nothing to clear
    }

    fn update(&mut self) {
        // No parameters
    }
}
