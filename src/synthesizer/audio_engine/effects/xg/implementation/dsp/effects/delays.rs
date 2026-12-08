//! DELAY L,C,R, DELAY L,R, ECHO and CROSS DELAY.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/delays.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::{InputEQ, input_eq_ranges};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::tapped_line::{BandLimited, TappedLine, TappedLineOptions};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{delay_samples, feedback_gain, high_damp_weight, level_gain};

/// The longest delay of DELAY L,C,R and L,R in 44.1 kHz samples (1486.0 ms on the MU2000, the S-YXG50 stops at 715
/// ms).
/// Equivalent to: LONG_DELAY
fn long_delay() -> f64 {
    delay_samples(14_860.0)
}

/// The longest delay of ECHO and CROSS DELAY in 44.1 kHz samples (743.0 ms on the MU2000, the S-YXG50 stops at 355
/// ms).
/// Equivalent to: SHORT_DELAY
fn short_delay() -> f64 {
    delay_samples(7430.0)
}

/// The line options of a delay whose given taps feed back. Every delay's feedback goes through the High Damp: the
/// feedback tap averaged with its read one 44.1 kHz sample later (`high_damp_weight` on the tap, the rest on the
/// later read, which is not read at High Damp 10, where its weight is 0). That is the MU2000's average of two
/// neighboring samples, kept on its grid: a first order filter at a higher rate has no zero at 22.05 kHz, so its
/// top octave would be off on every pass. Both reads are band-limited: the High Damp averages the two, so the
/// all-pass read's phase drift in the top octave would move the damping's response, and a strong feedback repeats
/// that on every pass.
/// - `taps`: The taps that feed back.
fn feedback_taps(taps: &'static [usize]) -> TappedLineOptions {
    TappedLineOptions {
        later: taps,
        band_limited: BandLimited::Taps(taps),
    }
}

/// The base of the delays: the stereo input EQ (parameters 13-16), which colors the dry path as well, and Dry/Wet
/// by the balance law.
struct XGDelayEffect {
    base: XGEffectBase,
    eq: InputEQ,
}

impl XGDelayEffect {
    /// `own` are the type's ranges, next to the ones every delay shares: Dry/Wet (parameter 10, the balance law) and the
    /// stereo input EQ (parameters 13-16), which colors the dry path as well (COMMON_RANGES).
    fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        own: &[(usize, i16, i16)],
    ) -> Self {
        let mut ranges = input_eq_ranges(ranges(own), 12, None);
        ranges[9] = (1, 127);
        Self {
            base: XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::Balance),
            eq: InputEQ::new(sample_rate, 12, None),
        }
    }

    fn clear(&mut self) {
        self.eq.clear();
    }

    fn update(&mut self) {
        self.eq.set(&self.base.parameters);
    }

    /// A delay time parameter in whole 44.1 kHz samples.
    fn delay(&self, parameter: usize) -> f64 {
        delay_samples(self.base.p(parameter) as f64)
    }
}

/// DELAY L,C,R (`05 00`): one line fed by the average of both inputs, a left, a right and a center tap, and a
/// feedback tap of its own. The center tap reaches both sides at its level.
/// Parameters: 1-3 left, right, center delay, 4 feedback delay (0.1 ms steps), 5 feedback level, 6 center level, 7
/// High Damp, 10 Dry/Wet, 13-16 input EQ.
pub struct XGDelayLCR {
    delay: XGDelayEffect,
    line: TappedLine,
    feedback: f64,
    center_level: f64,
    damp: f64,
}

impl XGDelayLCR {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [3333, 1667, 5000, 5000, 74, 100, 10, 0, 0, 32, 0, 60, 28, 64, 46, 64];
        let delay = XGDelayEffect::new(
            sample_rate,
            memory,
            block,
            defaults,
            &[
                (0, 1, 14_860),
                (1, 1, 14_860),
                (2, 1, 14_860),
                (3, 1, 14_860),
                (4, 1, 127),
                (6, 1, 10),
            ],
        );
        let mut effect = Self {
            delay,
            // Tap 3 feeds back
            line: TappedLine::new(sample_rate, memory, 4, long_delay(), feedback_taps(&[3])),
            feedback: 0.0,
            center_level: 0.0,
            damp: 1.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGDelayLCR {
    xg_effect_base!(delay.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let Self { delay, line, feedback, center_level, damp } = self;
        let XGDelayEffect { base, eq } = delay;
        let (dry, wet, damp, feedback, center_level) = (base.dry, base.wet, *damp, *feedback, *center_level);
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            line.read();
            let center = line.output[2] * center_level;
            let back = damp * line.output[3] + (1.0 - damp) * line.later[0];
            line.write(0.5 * (l + r) + feedback * back);
            output_left[i] = (l * dry + (line.output[0] + center) * wet) as f32;
            output_right[i] = (r * dry + (line.output[1] + center) * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.delay.clear();
        self.line.clear();
    }

    fn update(&mut self) {
        self.delay.update();
        for tap in 0..4 {
            self.line.set_tap(tap, self.delay.delay(tap));
        }
        let base = &self.delay.base;
        self.feedback = feedback_gain(base.p(4));
        self.center_level = level_gain(base.p(5));
        self.damp = high_damp_weight(base.p(6));
        self.line.set_later_reads(self.damp != 1.0);
    }
}

/// DELAY L,R (`06 00`): one line fed by the average of both inputs, a left and a right tap, and two feedback taps
/// that each feed back half the level.
/// Parameters: 1-2 left and right delay, 3-4 feedback delays 1 and 2 (0.1 ms steps), 5 feedback level, 6 High Damp,
/// 10 Dry/Wet, 13-16 input EQ.
pub struct XGDelayLR {
    delay: XGDelayEffect,
    line: TappedLine,
    feedback: f64,
    damp: f64,
}

impl XGDelayLR {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [2500, 3750, 3752, 3750, 87, 10, 0, 0, 0, 32, 0, 60, 28, 64, 46, 64];
        let delay = XGDelayEffect::new(
            sample_rate,
            memory,
            block,
            defaults,
            &[
                (0, 1, 14_860),
                (1, 1, 14_860),
                (2, 1, 14_860),
                (3, 1, 14_860),
                (4, 1, 127),
                (5, 1, 10),
            ],
        );
        let mut effect = Self {
            delay,
            // Taps 2 and 3 feed back
            line: TappedLine::new(sample_rate, memory, 4, long_delay(), feedback_taps(&[2, 3])),
            feedback: 0.0,
            damp: 1.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGDelayLR {
    xg_effect_base!(delay.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let Self { delay, line, feedback, damp } = self;
        let XGDelayEffect { base, eq } = delay;
        let (dry, wet, damp) = (base.dry, base.wet, *damp);
        let half = *feedback / 2.0;
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            line.read();
            let back = damp * (line.output[2] + line.output[3]) + (1.0 - damp) * (line.later[0] + line.later[1]);
            line.write(0.5 * (l + r) + half * back);
            output_left[i] = (l * dry + line.output[0] * wet) as f32;
            output_right[i] = (r * dry + line.output[1] * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.delay.clear();
        self.line.clear();
    }

    fn update(&mut self) {
        self.delay.update();
        for tap in 0..4 {
            self.line.set_tap(tap, self.delay.delay(tap));
        }
        let base = &self.delay.base;
        self.feedback = feedback_gain(base.p(4));
        self.damp = high_damp_weight(base.p(5));
        self.line.set_later_reads(self.damp != 1.0);
    }
}

/// ECHO (`07 00`): a line per side, each with its own feedback and a second tap at the delay 2 level.
/// Parameters: 1 left delay, 2 left feedback, 3 right delay, 4 right feedback, 5 High Damp, 6-7 left and right
/// delay 2, 8 delay 2 level, 10 Dry/Wet, 13-16 input EQ.
pub struct XGEcho {
    delay: XGDelayEffect,
    left: TappedLine,
    right: TappedLine,
    feedback_left: f64,
    feedback_right: f64,
    delay2_level: f64,
    damp: f64,
}

impl XGEcho {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [1700, 80, 1780, 80, 10, 1700, 1780, 0, 0, 40, 0, 60, 28, 64, 46, 64];
        let delay = XGDelayEffect::new(
            sample_rate,
            memory,
            block,
            defaults,
            &[
                (0, 1, 7430),
                (1, 1, 127),
                (2, 1, 7430),
                (3, 1, 127),
                (4, 1, 10),
                (5, 1, 7430),
                (6, 1, 7430),
            ],
        );
        // Tap 0 feeds back, tap 1 is the second delay
        let mut line = || TappedLine::new(sample_rate, memory, 2, short_delay(), feedback_taps(&[0]));
        let mut effect = Self {
            delay,
            left: line(),
            right: line(),
            feedback_left: 0.0,
            feedback_right: 0.0,
            delay2_level: 0.0,
            damp: 1.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGEcho {
    xg_effect_base!(delay.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let (feedback_left, feedback_right) = (self.feedback_left, self.feedback_right);
        let (damp, delay2_level) = (self.damp, self.delay2_level);
        let Self { delay, left, right, .. } = self;
        let XGDelayEffect { base, eq } = delay;
        let (dry, wet) = (base.dry, base.wet);
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            left.read();
            right.read();
            let back_l = damp * left.output[0] + (1.0 - damp) * left.later[0];
            let back_r = damp * right.output[0] + (1.0 - damp) * right.later[0];
            left.write(l + feedback_left * back_l);
            right.write(r + feedback_right * back_r);
            output_left[i] = (l * dry + (left.output[0] + left.output[1] * delay2_level) * wet) as f32;
            output_right[i] = (r * dry + (right.output[0] + right.output[1] * delay2_level) * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.delay.clear();
        self.left.clear();
        self.right.clear();
    }

    fn update(&mut self) {
        self.delay.update();
        self.left.set_tap(0, self.delay.delay(0));
        self.left.set_tap(1, self.delay.delay(5));
        self.right.set_tap(0, self.delay.delay(2));
        self.right.set_tap(1, self.delay.delay(6));
        let base = &self.delay.base;
        self.feedback_left = feedback_gain(base.p(1));
        self.feedback_right = feedback_gain(base.p(3));
        self.damp = high_damp_weight(base.p(4));
        self.left.set_later_reads(self.damp != 1.0);
        self.right.set_later_reads(self.damp != 1.0);
        self.delay2_level = level_gain(base.p(7));
        // Without its level the second tap is not read
        let reads = if self.delay2_level == 0.0 { 1 } else { 2 };
        self.left.set_read_count(reads);
        self.right.set_read_count(reads);
    }
}

/// CROSS DELAY (`08 00`): two lines feeding each other, so the echoes alternate between the sides. Each crossing
/// goes through the feedback level and the High Damp. The input select sends the average of both inputs into the
/// line that reaches the right first (L) or the left first (R), or each input into its own line (L&R).
/// Parameters: 1 L to R delay, 2 R to L delay, 3 feedback level, 4 input select (L, R, L&R), 5 High Damp, 10
/// Dry/Wet, 13-16 input EQ.
pub struct XGCrossDelay {
    delay: XGDelayEffect,
    /// The line read toward the right, after the L to R delay.
    to_right: TappedLine,
    /// The line read toward the left, after the R to L delay.
    to_left: TappedLine,
    feedback: f64,
    input_select: i32,
    damp: f64,
}

impl XGCrossDelay {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [1700, 1750, 111, 1, 10, 0, 0, 0, 0, 32, 0, 60, 28, 64, 46, 64];
        let delay = XGDelayEffect::new(
            sample_rate,
            memory,
            block,
            defaults,
            &[(0, 1, 7430), (1, 1, 7430), (2, 1, 127), (3, 0, 2), (4, 1, 10)],
        );
        let mut line = || TappedLine::new(sample_rate, memory, 1, short_delay(), feedback_taps(&[0]));
        let mut effect = Self {
            delay,
            to_right: line(),
            to_left: line(),
            feedback: 0.0,
            input_select: 0,
            damp: 1.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGCrossDelay {
    xg_effect_base!(delay.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let (damp, feedback, input_select) = (self.damp, self.feedback, self.input_select);
        let Self { delay, to_right, to_left, .. } = self;
        let XGDelayEffect { base, eq } = delay;
        let (dry, wet) = (base.dry, base.wet);
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            to_right.read();
            to_left.read();
            let right = to_right.output[0];
            let left = to_left.output[0];
            // L and R send the average into one line, L&R each side into its own
            let mono = 0.5 * (l + r);
            let (into_right, into_left) = match input_select {
                0 => (mono, 0.0),
                1 => (0.0, mono),
                _ => (l, r),
            };
            let back_from_left = damp * left + (1.0 - damp) * to_left.later[0];
            let back_from_right = damp * right + (1.0 - damp) * to_right.later[0];
            to_right.write(into_right + feedback * back_from_left);
            to_left.write(into_left + feedback * back_from_right);
            output_left[i] = (l * dry + left * wet) as f32;
            output_right[i] = (r * dry + right * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.delay.clear();
        self.to_right.clear();
        self.to_left.clear();
    }

    fn update(&mut self) {
        self.delay.update();
        self.to_right.set_tap(0, self.delay.delay(0));
        self.to_left.set_tap(0, self.delay.delay(1));
        let base = &self.delay.base;
        self.feedback = feedback_gain(base.p(2));
        self.input_select = base.p(3);
        self.damp = high_damp_weight(base.p(4));
        self.to_right.set_later_reads(self.damp != 1.0);
        self.to_left.set_later_reads(self.damp != 1.0);
    }
}
