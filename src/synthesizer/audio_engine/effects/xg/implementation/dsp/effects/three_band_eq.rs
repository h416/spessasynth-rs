//! 3BAND EQ: a low shelf, a mid peaking band and a high shelf.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/three_band_eq.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::FirstOrderFilter;
use crate::synthesizer::audio_engine::effects::dsp::svf_section::SvfSection;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{eq_frequency, eq_gain, eq_q};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::Parameters;

/// One channel of the 3-band EQ: the low shelf, the mid peaking band and the high shelf. Each shelf is two equal
/// first order sections with half the gain each, which makes it steeper than one section.
struct ThreeBandChain {
    low1: FirstOrderFilter,
    low2: FirstOrderFilter,
    mid: SvfSection,
    high1: FirstOrderFilter,
    high2: FirstOrderFilter,
}

impl ThreeBandChain {
    fn new(sample_rate: f64) -> Self {
        Self {
            low1: FirstOrderFilter::new(sample_rate),
            low2: FirstOrderFilter::new(sample_rate),
            mid: SvfSection::new(sample_rate),
            high1: FirstOrderFilter::new(sample_rate),
            high2: FirstOrderFilter::new(sample_rate),
        }
    }

    /// `p` are the type's parameters.
    fn set(&mut self, p: &Parameters) {
        let low_frequency = eq_frequency(p[5] as i32);
        let low_gain = eq_gain(p[0] as i32) / 2.0;
        let high_frequency = eq_frequency(p[6] as i32);
        let high_gain = eq_gain(p[4] as i32) / 2.0;
        self.low1.set_low_shelf_plateau(low_frequency, low_gain);
        self.low2.set_low_shelf_plateau(low_frequency, low_gain);
        self.mid
            .set_peaking(eq_frequency(p[1] as i32), eq_q(p[3] as i32), eq_gain(p[2] as i32));
        self.high1.set_high_shelf_plateau(high_frequency, high_gain);
        self.high2.set_high_shelf_plateau(high_frequency, high_gain);
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let low = self.low2.process(self.low1.process(x));
        self.high2.process(self.high1.process(self.mid.process(low)))
    }

    fn clear(&mut self) {
        self.low1.clear();
        self.low2.clear();
        self.mid.clear();
        self.high1.clear();
        self.high2.clear();
    }
}

/// 3BAND EQ (`4C 00`): a low shelf, a mid peaking band and a high shelf. In the mono input mode (the default) both
/// outputs carry the EQ'd average of the two inputs, in the stereo mode each side is EQ'd on its own (the S-YXG50
/// ignores the mode, the MU2000 does not). The output is the EQ'd input in both connections.
/// Parameters: 1 low gain, 2 mid frequency (100 Hz-10 kHz), 3 mid gain, 4 mid width (Q 1.0-12.0), 5 high gain, 6
/// low frequency (50 Hz-2 kHz), 7 high frequency (500 Hz-16 kHz), 15 input mode (mono, stereo).
pub struct XGThreeBandEQ {
    base: XGEffectBase,
    left: ThreeBandChain,
    right: ThreeBandChain,
    stereo: bool,
}

impl XGThreeBandEQ {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [70, 34, 60, 10, 70, 28, 46, 0, 0, 127, 0, 0, 0, 0, 0, 0];
        let ranges = ranges(&[
            (0, 52, 76),
            (1, 14, 54),
            (2, 52, 76),
            (3, 10, 120),
            (4, 52, 76),
            (5, 8, 40),
            (6, 28, 58),
            (14, 0, 1),
        ]);
        let mut effect = Self {
            base: XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::None),
            left: ThreeBandChain::new(sample_rate),
            right: ThreeBandChain::new(sample_rate),
            stereo: false,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGThreeBandEQ {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        if self.stereo {
            for i in 0..sample_count {
                output_left[i] = self.left.process(input_left[i] as f64) as f32;
                output_right[i] = self.right.process(input_right[i] as f64) as f32;
            }
            return;
        }
        for i in 0..sample_count {
            let y = self.left.process(0.5 * (input_left[i] as f64 + input_right[i] as f64));
            output_left[i] = y as f32;
            output_right[i] = y as f32;
        }
    }

    fn clear(&mut self) {
        self.left.clear();
        self.right.clear();
    }

    fn update(&mut self) {
        let p = &self.base.parameters;
        let stereo = p[14] == 1;
        // The right chain starts from silence when the mode turns stereo
        if stereo && !self.stereo {
            self.right.clear();
        }
        self.stereo = stereo;
        self.left.set(p);
        self.right.set(p);
    }
}
