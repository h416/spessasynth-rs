//! TREMOLO and AUTO PAN.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/tremolo.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::lfo::{Lfo, bent_triangle, raised_cosine, wrap_phase};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::{InputEQ, input_eq_ranges};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::modulated_line::ModulatedLine;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{LFO_START, MODULATION_TAP_LEVEL, lfo_frequency, phase_lead, pitch_sweep};

/// The longest read in 44.1 kHz samples: 1 sample after the input plus the widest sweep.
/// Equivalent to: LONGEST_READ
fn longest_read() -> f64 {
    1.0 + pitch_sweep(127)
}

/// TREMOLO (`46 00`): a tap per side, 1 sample of 44.1 kHz after the input (the S-YXG50 reads 1.47 ms later), on a
/// near sine sweep (`bent_triangle`, the S-YXG50 smooths the triangle with a one-pole and a bias at slow rates)
/// that lowers the gain (AM depth, at 127 down to silence) and delays the read (PM depth, up to 2.8 ms) together.
/// The right side leads the left by the LFO phase difference. In the mono input mode both sides read one line fed
/// by the average of the inputs, in the stereo mode each input has its own. The output is the effect alone (no
/// Dry/Wet), 3 dB above the line at full gain.
/// Parameters: 1 LFO frequency, 2 AM depth, 3 PM depth, 6-9 input EQ (low and high shelf), 11-13 EQ mid frequency,
/// gain and width, 14 LFO phase difference, 15 input mode (mono, stereo).
pub struct XGTremolo {
    base: XGEffectBase,
    eq: InputEQ,
    lfo: Lfo,
    left: ModulatedLine,
    right: ModulatedLine,
    stereo: bool,
    amplitude: f64,
    /// How far the right side leads the left in LFO phase units (2 per cycle).
    right_lead: f64,
}

impl XGTremolo {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [83, 56, 0, 0, 0, 28, 64, 46, 64, 127, 40, 64, 10, 64, 0, 0];
        let ranges = input_eq_ranges(ranges(&[(9, 1, 127), (13, 4, 124), (14, 0, 1)]), 5, Some(10));
        let base = XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::None);
        let left = ModulatedLine::new(sample_rate, memory, 2, longest_read(), false);
        let right = ModulatedLine::new(sample_rate, memory, 1, longest_read(), false);
        let mut effect = Self {
            base,
            eq: InputEQ::new(sample_rate, 5, Some(10)),
            lfo: Lfo::new(sample_rate),
            left,
            right,
            stereo: false,
            amplitude: 0.0,
            right_lead: 0.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGTremolo {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let Self { eq, left, right, lfo, .. } = self;
        let (amplitude, right_lead, stereo) = (self.amplitude, self.right_lead, self.stereo);
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let p = lfo.process();
            let u = bent_triangle(p);
            let v = bent_triangle(wrap_phase(p + right_lead));
            let (tap_l, tap_r) = if stereo {
                left.position[0] = u;
                right.position[0] = v;
                left.read(1);
                right.read(1);
                left.write(l);
                right.write(r);
                (left.output[0], right.output[0])
            } else {
                left.position[0] = u;
                left.position[1] = v;
                left.read(2);
                left.write(0.5 * (l + r));
                (left.output[0], left.output[1])
            };
            output_left[i] = (tap_l * MODULATION_TAP_LEVEL * (1.0 - amplitude * u)) as f32;
            output_right[i] = (tap_r * MODULATION_TAP_LEVEL * (1.0 - amplitude * v)) as f32;
        }
    }

    fn clear(&mut self) {
        self.eq.clear();
        self.left.clear();
        self.right.clear();
        self.lfo.phase = LFO_START;
    }

    fn update(&mut self) {
        let base = &self.base;
        self.eq.set(&base.parameters);
        self.lfo.set_rate(lfo_frequency(base.p(0)));
        self.amplitude = base.p(1) as f64 / 127.0;
        let sweep = pitch_sweep(base.p(2));
        self.left.set_tap(0, 1.0, sweep, 0.0);
        self.left.set_tap(1, 1.0, sweep, 0.0);
        self.right.set_tap(0, 1.0, sweep, 0.0);
        self.right_lead = phase_lead(base.p(13));
        let stereo = base.p(14) == 1;
        // The right line starts from silence when the mode turns stereo
        if stereo && !self.stereo {
            self.right.clear();
        }
        self.stereo = stereo;
    }
}

/// The cubic soft clip of the smooth pan directions: a sine pushed toward its ends, `(3 v - v^3) / 2` of the sine
/// `v` (-1 to 1), so it rests a while at each side.
/// - `phase`: The LFO phase, -1 to 1.
#[inline]
fn soft_pan(phase: f64) -> f64 {
    let v = 2.0 * raised_cosine(phase) - 1.0;
    0.5 + 0.25 * v * (3.0 - v * v)
}

/// The near square of the L/R direction: the sine times 7.75, clipped, so a move takes 2 % of the cycle.
/// - `phase`: The LFO phase, -1 to 1.
#[inline]
fn hard_pan(phase: f64) -> f64 {
    0.0f64.max(1.0f64.min(0.5 + 7.75 * (2.0 * raised_cosine(phase) - 1.0)))
}

/// The LFO phase leads of the left and right sides per pan direction (0-5: L<->R, L->R, L<-R, L turn, R turn, L/R),
/// in phase units (2 per cycle): half a cycle apart, a sixth, a quarter (the turns) or half (L/R).
const DIRECTIONS: [(f64, f64); 6] = [
    (0.0, 1.0),
    (1.0 / 3.0, 0.0),
    (0.0, 1.0 / 3.0),
    (1.0 / 2.0, 0.0),
    (0.0, 1.0 / 2.0),
    (0.0, 1.0),
];

/// AUTO PAN (`47 00`): a tap per side of a line fed by the average of both inputs, 1 sample of 44.1 kHz after the
/// input, whose gain falls by the L/R depth as the LFO moves it away. The directions set the sides' LFO phases. The
/// MU2000 shapes the sine with a cubic soft clip (the S-YXG50 uses a smoothed triangle), and L/R with a steep
/// clipped sine (the S-YXG50 a trapezoid). The turning directions also delay the reads by the F/R depth (up to 2.8
/// ms) as the gain falls. The output is the effect alone (no Dry/Wet), at the line's level at full gain.
/// Parameters: 1 LFO frequency, 2 L/R depth, 3 F/R depth, 4 pan direction, 6-9 input EQ (low and high shelf), 11-13
/// EQ mid frequency, gain and width.
pub struct XGAutoPan {
    base: XGEffectBase,
    eq: InputEQ,
    lfo: Lfo,
    line: ModulatedLine,
    amplitude: f64,
    left_lead: f64,
    right_lead: f64,
    hard: bool,
}

impl XGAutoPan {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [76, 80, 32, 5, 0, 28, 64, 46, 64, 127, 40, 64, 10, 0, 0, 0];
        let ranges = input_eq_ranges(ranges(&[(3, 0, 5), (9, 1, 127)]), 5, Some(10));
        let base = XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::None);
        let mut effect = Self {
            base,
            eq: InputEQ::new(sample_rate, 5, Some(10)),
            lfo: Lfo::new(sample_rate),
            line: ModulatedLine::new(sample_rate, memory, 2, longest_read(), false),
            amplitude: 0.0,
            left_lead: 0.0,
            right_lead: 1.0,
            hard: false,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGAutoPan {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let Self { eq, line, lfo, .. } = self;
        let (amplitude, left_lead, right_lead, hard) =
            (self.amplitude, self.left_lead, self.right_lead, self.hard);
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let p = lfo.process();
            let pl = wrap_phase(p + left_lead);
            let pr = wrap_phase(p + right_lead);
            let x = if hard { hard_pan(pl) } else { soft_pan(pl) };
            let y = if hard { hard_pan(pr) } else { soft_pan(pr) };
            line.position[0] = x;
            line.position[1] = y;
            line.read(2);
            line.write(0.5 * (l + r));
            output_left[i] = (line.output[0] * (1.0 - amplitude * x)) as f32;
            output_right[i] = (line.output[1] * (1.0 - amplitude * y)) as f32;
        }
    }

    fn clear(&mut self) {
        self.eq.clear();
        self.line.clear();
        self.lfo.phase = LFO_START;
    }

    fn update(&mut self) {
        let base = &self.base;
        self.eq.set(&base.parameters);
        self.lfo.set_rate(lfo_frequency(base.p(0)));
        self.amplitude = base.p(1) as f64 / 127.0;
        let direction = base.p(3);
        (self.left_lead, self.right_lead) = DIRECTIONS[direction as usize];
        self.hard = direction == 5;
        // Front and back only for the turns
        let sweep = if direction == 3 || direction == 4 {
            pitch_sweep(base.p(2))
        } else {
            0.0
        };
        self.line.set_tap(0, 1.0, sweep, 0.0);
        self.line.set_tap(1, 1.0, sweep, 0.0);
    }
}
