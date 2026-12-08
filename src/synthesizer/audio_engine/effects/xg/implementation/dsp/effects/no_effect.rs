//! NO EFFECT: silence.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/no_effect.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, XGEffect, XGEffectBase, ranges, xg_effect_base};

/// NO EFFECT (`00 00`): silence in both connections. In the variation block's insertion connection it mutes the
/// part, which the MU2000 does as well.
pub struct XGNoEffect {
    base: XGEffectBase,
}

impl XGNoEffect {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let mut effect = Self {
            base: XGEffectBase::new(sample_rate, memory, block, [0; 16], ranges(&[]), XGMixLaw::None),
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGNoEffect {
    xg_effect_base!();

    fn render(
        &mut self,
        _input_left: &[f32],
        _input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        output_left[..sample_count].fill(0.0);
        output_right[..sample_count].fill(0.0);
    }

    fn clear(&mut self) {
        // Nothing to clear
    }

    fn update(&mut self) {
        // No parameters
    }
}
