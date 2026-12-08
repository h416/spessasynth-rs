//! ROTARY SP: four moving taps of a line.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/rotary_speaker.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::lfo::{Lfo, bent_triangle, wrap_phase};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::{InputEQ, input_eq_ranges};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::modulated_line::ModulatedLine;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{LFO_START, MODULATION_TAP_LEVEL, lfo_frequency, pitch_sweep};

/// ROTARY SP (`45 00`): four taps of a line fed by the average of both inputs, no horn and drum split and no speed
/// switch. A (left), B (right) and C (both sides) sweep on a near sine (`bent_triangle`, the S-YXG50 smooths the
/// triangle with a one-pole) a third of a cycle apart (B ahead of A, C behind), and their gain falls with the sweep
/// (amplitude modulation, 6 dB at full depth on the MU2000, 9.5 dB on the S-YXG50). D (both sides) sweeps at twice
/// the LFO frequency a quarter of its cycle ahead, without amplitude modulation. Every sweep starts 1 sample of
/// 44.1 kHz after the input (the S-YXG50 sweeps from a quarter of the depth on). The input EQ colors the dry path
/// as well, its mid band defaults to a -12 dB notch at 900 Hz on the MU2000. Dry/Wet is the equal power law.
/// Parameters: 1 LFO frequency, 2 LFO depth, 6-9 input EQ (low and high shelf), 10 Dry/Wet, 11-13 EQ mid frequency,
/// gain and width.
pub struct XGRotarySpeaker {
    base: XGEffectBase,
    eq: InputEQ,
    line: ModulatedLine,
    lfo: Lfo,
    /// The LFO of tap D, at twice the frequency.
    double: Lfo,
    /// How much of a tap's gain the end of its sweep takes away.
    amplitude: f64,
}

impl XGRotarySpeaker {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [81, 35, 0, 0, 0, 24, 60, 45, 54, 127, 33, 52, 30, 0, 0, 0];
        let ranges = input_eq_ranges(ranges(&[(9, 1, 127)]), 5, Some(10));
        let base = XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::EqualPower);
        let mut effect = Self {
            base,
            eq: InputEQ::new(sample_rate, 5, Some(10)),
            line: ModulatedLine::new(sample_rate, memory, 4, 1.0 + pitch_sweep(127), false),
            lfo: Lfo::new(sample_rate),
            double: Lfo::new(sample_rate),
            amplitude: 0.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGRotarySpeaker {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let Self { base, eq, line, lfo, double, amplitude } = self;
        let (dry, amplitude) = (base.dry, *amplitude);
        // A tap's gain at the start of its sweep
        let wet = base.wet * MODULATION_TAP_LEVEL;
        // A third of a cycle is 2/3 of a phase unit, a quarter is 1/2
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let p = lfo.process();
            let a = bent_triangle(p);
            let b = bent_triangle(wrap_phase(p + 2.0 / 3.0));
            let c = bent_triangle(wrap_phase(p - 2.0 / 3.0));
            line.position[0] = a;
            line.position[1] = b;
            line.position[2] = c;
            line.position[3] = bent_triangle(wrap_phase(double.process() + 0.5));
            line.read(4);
            line.write(0.5 * (l + r));
            let output = &line.output;
            let shared = output[2] * (1.0 - amplitude * c) + output[3];
            output_left[i] = (l * dry + (output[0] * (1.0 - amplitude * a) + shared) * wet) as f32;
            output_right[i] = (r * dry + (output[1] * (1.0 - amplitude * b) + shared) * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.eq.clear();
        self.line.clear();
        self.lfo.phase = LFO_START;
        self.double.phase = LFO_START;
    }

    fn update(&mut self) {
        let base = &self.base;
        self.eq.set(&base.parameters);
        let hz = lfo_frequency(base.p(0));
        self.lfo.set_rate(hz);
        self.double.set_rate(2.0 * hz);
        let sweep = pitch_sweep(base.p(1));
        for tap in 0..4 {
            self.line.set_tap(tap, 1.0, sweep, 0.0);
        }
        // The amplitude depth saturates from 32 up
        self.amplitude = (0.5 * (4 * base.p(1)).min(127) as f64) / 127.0;
    }
}
