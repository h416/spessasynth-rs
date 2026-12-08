//! PHASER 1 and PHASER 2.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/phasers.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::XGBlock;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Ranges, XGEffect, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::allpass_chain::{AllpassChain, SampleLag};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::input_eq_ranges;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{feedback_gain, phaser_sweep};
use super::sweep_effect::XGSweepEffect;

/// The PHASER 2 right side's offset against the left's, in the offset value (not in Hz). Nominally 15/16, measured
/// 0.93794 from offset 32 to 127, which keeps its feedback resonances where the MU2000's are.
const RIGHT_OFFSET: f64 = 0.937_94;

/// The ranges of a phaser: the ones both share (feedback, the input EQ and Dry/Wet) and its own two.
/// Equivalent to: `{ ...COMMON_RANGES, ... }`
fn phaser_ranges(own: [(usize, i16, i16); 2]) -> Ranges {
    input_eq_ranges(ranges(&[(3, 1, 127), (9, 1, 127), own[0], own[1]]), 5, None)
}

/// PHASER 1 (`48 00`): the average of both inputs through one chain of 4-12 all-passes with the feedback from its
/// end. The MU2000 runs it as two halves with a sample of delay between them and reads the outputs a sample late,
/// so the chain has a lag in front and one behind. Diffusion 1 (stereo, the default) takes the left output one
/// section early and the right one inverted, Diffusion 0 (mono) gives both sides the end of the chain.
/// Parameters: 1 LFO frequency, 2 depth, 3 offset, 4 feedback, 6-9 input EQ, 10 Dry/Wet, 11 stages, 12 diffusion.
pub struct XGPhaser1 {
    sweep: XGSweepEffect,
    chain: AllpassChain,
    /// The lag of the left output, which leaves the chain a section early.
    left_lag: SampleLag,
    stereo: bool,
}

impl XGPhaser1 {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [8, 111, 74, 104, 0, 28, 64, 46, 64, 64, 6, 1, 64, 0, 0, 0];
        let ranges = phaser_ranges([(10, 4, 12), (11, 0, 1)]);
        let mut effect = Self {
            sweep: XGSweepEffect::new(sample_rate, memory, block, defaults, ranges),
            chain: AllpassChain::new(sample_rate, 12, 1, 1),
            left_lag: SampleLag::new(sample_rate),
            stereo: true,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGPhaser1 {
    xg_effect_base!(sweep.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let Self { sweep, chain, left_lag, stereo } = self;
        let XGSweepEffect { base, eq, lfo, bottom, span } = sweep;
        let (bottom, span, dry, wet, stereo) = (*bottom, *span, base.dry, base.wet, *stereo);
        // The left output's section: the lag in front, then all but the last all-pass
        let early = base.p(10) as usize - 1;
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            chain.set_coefficient(phaser_sweep(bottom + span * lfo.process().abs()));
            let end = chain.process(0.5 * (l + r));
            let side = left_lag.process(chain.taps[early]);
            output_left[i] = (l * dry + (if stereo { side } else { end }) * wet) as f32;
            output_right[i] = (r * dry + (if stereo { -end } else { end }) * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.sweep.clear();
        self.chain.clear();
        self.left_lag.clear();
    }

    fn update(&mut self) {
        self.sweep.update();
        let base = &self.sweep.base;
        self.chain.set_stages(base.p(10) as usize);
        self.chain.set_feedback(feedback_gain(base.p(3)));
        self.stereo = base.p(11) == 1;
    }
}

/// PHASER 2 (`48 08`): a chain of 3-6 all-passes per side, each with its own feedback from its end and read a
/// sample late. The right side sweeps from 0.938 of the offset (`RIGHT_OFFSET`), and its LFO is the left triangle
/// shifted by the phase difference and folded back into its range, like the MU2000's: 64 is none, 4 and 124 are a
/// true 180 degrees, but 34 and 94 (-90 and +90) sweep half the range at twice the rate.
/// Parameters: 1 LFO frequency, 2 depth, 3 offset, 4 feedback, 6-9 input EQ, 10 Dry/Wet, 11 stages, 13 LFO phase
/// difference.
pub struct XGPhaser2 {
    sweep: XGSweepEffect,
    left: AllpassChain,
    right: AllpassChain,
    /// The right side's sweep bottom and span, in values of parameter 3.
    right_bottom: f64,
    right_span: f64,
    /// The phase difference in half cycles of the triangle (-1 to 1).
    shift: f64,
}

impl XGPhaser2 {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [8, 111, 74, 108, 0, 28, 64, 46, 64, 64, 5, 1, 4, 0, 0, 0];
        let ranges = phaser_ranges([(10, 3, 6), (12, 4, 124)]);
        let mut effect = Self {
            sweep: XGSweepEffect::new(sample_rate, memory, block, defaults, ranges),
            left: AllpassChain::new(sample_rate, 6, 0, 1),
            right: AllpassChain::new(sample_rate, 6, 0, 1),
            right_bottom: 0.0,
            right_span: 0.0,
            shift: 0.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGPhaser2 {
    xg_effect_base!(sweep.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let (right_bottom, right_span, shift) = (self.right_bottom, self.right_span, self.shift);
        let Self { sweep, left, right, .. } = self;
        let XGSweepEffect { base, eq, lfo, bottom, span } = sweep;
        let (bottom, span, dry, wet) = (*bottom, *span, base.dry, base.wet);
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let triangle = lfo.process().abs();
            // The right triangle is the left one moved and folded at both ends, not a phase shift
            let mut folded = triangle + shift;
            if folded < 0.0 {
                folded = -folded;
            } else if folded > 1.0 {
                folded = 2.0 - folded;
            }
            left.set_coefficient(phaser_sweep(bottom + span * triangle));
            right.set_coefficient(phaser_sweep(right_bottom + right_span * folded));
            output_left[i] = (l * dry + left.process(l) * wet) as f32;
            output_right[i] = (r * dry + right.process(r) * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.sweep.clear();
        self.left.clear();
        self.right.clear();
    }

    fn update(&mut self) {
        self.sweep.update();
        let base = &self.sweep.base;
        let feedback = feedback_gain(base.p(3));
        self.left.set_stages(base.p(10) as usize);
        self.left.set_feedback(feedback);
        self.right.set_stages(base.p(10) as usize);
        self.right.set_feedback(feedback);
        self.right_bottom = RIGHT_OFFSET * base.p(2) as f64;
        self.right_span = ((127.0 - self.right_bottom) * base.p(1) as f64) / 127.0;
        // 3 degrees per step from 64, so 60 steps are half a cycle
        self.shift = (base.p(12) - 64) as f64 / 60.0;
    }
}
