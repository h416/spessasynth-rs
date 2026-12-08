//! SYMPHONIC: three taps of a line on a slow and a fast LFO.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/symphonic.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::lfo::{Lfo, bent_triangle, wrap_phase};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::{InputEQ, input_eq_ranges};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::modulated_line::ModulatedLine;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{
    LFO_START, lfo_frequency, longest_offset, offset_samples, symphonic_fast_sweep, symphonic_slow_sweep,
};

/// The spacing of the symphonic's taps in 44.1 kHz samples.
const TAP_SPACING: f64 = 64.0;

/// SYMPHONIC (`44 00`): three taps of a line fed by the average of both inputs, A on the left, B on the right and C
/// on both, 64 samples of 44.1 kHz apart from 2 samples after the delay offset (A, C, B). Each tap sweeps away from
/// its start by a slow sine (the LFO frequency) plus a fast triangle at 8 times the frequency. B runs a third of a
/// cycle ahead of A on both LFOs, C a third behind. The MU2000 sweeps from the start (the S-YXG50 sweeps the middle
/// half of a sweep twice as large, 0.7 ms later at the defaults) with a near sine (`bent_triangle`, the S-YXG50
/// smooths the triangle with a one-pole), and its taps are at the line's level (+1.6 dB against the S-YXG50). The
/// input EQ colors the dry path as well, Dry/Wet is the equal power law.
/// Parameters: 1 LFO frequency, 2 LFO depth, 3 delay offset, 6-9 input EQ (low and high shelf), 10 Dry/Wet, 11-13
/// EQ mid frequency, gain and width.
pub struct XGSymphonic {
    base: XGEffectBase,
    eq: InputEQ,
    line: ModulatedLine,
    slow: Lfo,
    fast: Lfo,
}

impl XGSymphonic {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [12, 25, 16, 0, 0, 28, 64, 46, 64, 127, 46, 64, 10, 0, 0, 0];
        let ranges = input_eq_ranges(ranges(&[(9, 1, 127)]), 5, Some(10));
        let base = XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::EqualPower);
        // At full depth from LFO value 104 on, a tap moves faster than the line runs, so its read runs backward
        // At 48 kHz such a tap crosses more than a 44.1 kHz sample per sample, where its all-pass reads start again
        // We keep the all-pass read there (`ModulatedLine`), as such a sweep is noise more than pitch
        let longest =
            2.0 + 2.0 * TAP_SPACING + longest_offset() + symphonic_slow_sweep(127) + symphonic_fast_sweep(127);
        let mut effect = Self {
            base,
            eq: InputEQ::new(sample_rate, 5, Some(10)),
            line: ModulatedLine::new(sample_rate, memory, 3, longest, false),
            slow: Lfo::new(sample_rate),
            fast: Lfo::new(sample_rate),
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGSymphonic {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let Self { base, eq, line, slow, fast } = self;
        let (dry, wet) = (base.dry, base.wet);
        // A third of a cycle is 2/3 of a phase unit
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let p = slow.process();
            let q = fast.process();
            line.position[0] = bent_triangle(p);
            line.position2[0] = q.abs();
            line.position[1] = bent_triangle(wrap_phase(p + 2.0 / 3.0));
            line.position2[1] = wrap_phase(q + 2.0 / 3.0).abs();
            line.position[2] = bent_triangle(wrap_phase(p - 2.0 / 3.0));
            line.position2[2] = wrap_phase(q - 2.0 / 3.0).abs();
            line.read(3);
            line.write(0.5 * (l + r));
            let output = &line.output;
            output_left[i] = (l * dry + (output[0] + output[2]) * wet) as f32;
            output_right[i] = (r * dry + (output[1] + output[2]) * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.eq.clear();
        self.line.clear();
        self.slow.phase = LFO_START;
        self.fast.phase = LFO_START;
    }

    fn update(&mut self) {
        let p = &self.base;
        self.eq.set(&p.parameters);
        let hz = lfo_frequency(p.p(0));
        self.slow.set_rate(hz);
        self.fast.set_rate(8.0 * hz);
        let base = 2.0 + offset_samples(p.p(2));
        let slow_depth = symphonic_slow_sweep(p.p(1));
        let fast_depth = symphonic_fast_sweep(p.p(1));
        self.line.set_tap(0, base, slow_depth, fast_depth);
        self.line.set_tap(1, base + 2.0 * TAP_SPACING, slow_depth, fast_depth);
        self.line.set_tap(2, base + TAP_SPACING, slow_depth, fast_depth);
    }
}
