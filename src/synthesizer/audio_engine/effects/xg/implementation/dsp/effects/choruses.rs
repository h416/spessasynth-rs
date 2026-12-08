//! The choruses, celestes and flangers.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/choruses.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, Ranges, XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::lfo::{Lfo, bent_triangle, raised_cosine, wrap_phase};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::{InputEQ, input_eq_ranges};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::modulated_line::ModulatedLine;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{
    LFO_START, MODULATION_TAP_LEVEL, chorus_feedback, chorus_sweep, feedback_gain, flanger_sweep, lfo_frequency,
    longest_offset, offset_samples, phase_lead,
};

/// How much later the celestes' tap C sits than A and B, in 44.1 kHz samples (MU2000 measurement, the S-YXG50 has
/// the same).
const CELESTE_C_LATE: f64 = 64.0;

/// The gain of a CHORUS 3 tap against its line (+0.40 dB, MU2000 measurement).
const CHORUS_3_TAP_LEVEL: f64 = 1.0467;

/// The gain of a celeste tap against its line (-1.16 dB, MU2000 measurement).
const CELESTE_TAP_LEVEL: f64 = 0.875;

/// The longest read of any chorus program in 44.1 kHz samples: the 1-sample base, the 50 ms offset, the widest
/// chorus sweep and the celeste's tap C after it. CHORUS 3's triangle sweeps one sample more than the chorus sweep
/// at depth 127 (1025 samples), which fits in the 64 samples added for tap C.
/// Equivalent to: LONGEST_READ
fn longest_read() -> f64 {
    1.0 + longest_offset() + chorus_sweep(127) + CELESTE_C_LATE
}

/// The ranges of the choruses and celestes: feedback, Dry/Wet, the input EQ with its mid band and the input mode.
/// Equivalent to: CHORUS_RANGES
fn chorus_ranges() -> Ranges {
    input_eq_ranges(ranges(&[(2, 1, 127), (9, 1, 127), (14, 0, 1)]), 5, Some(10))
}

/// The base of the chorus programs (choruses, flangers, CHORUS 3, celestes): the input EQ (parameters 6-9 and the
/// mid band 11-13, on the dry path too), the equal power Dry/Wet, the LFO and a line per side. In the mono input
/// mode the average of both inputs feeds the left line, which every tap reads. In the stereo mode each input feeds
/// its own line. Every read sits 1 sample of 44.1 kHz after the offset (parameter 4, table #2) and sweeps away from
/// it (MU2000 measurement). The MU2000's chorus block has no mid band, its variation and insertion blocks apply it.
struct XGChorusBase {
    base: XGEffectBase,
    eq: InputEQ,
    lfo: Lfo,
    left: ModulatedLine,
    right: ModulatedLine,
    /// Whether each input feeds its own line (the stereo input mode, or a type without the mode).
    stereo: bool,
    /// The gain of the taps that feed back into the lines.
    feedback: f64,
    /// 1 in the chorus block, whose chorus, flanger and celeste programs read the right side's own tap a 44.1 kHz
    /// sample later, 0 in the variation and insertion blocks. CHORUS 3 does not use it (it moves its left sine tap
    /// instead).
    chorus_block_late: f64,
    /// Whether parameter 15 picks the input mode (mono or stereo). Without it the type is always stereo.
    has_input_mode: bool,
}

impl XGChorusBase {
    /// - `left_taps`: The taps of the left line.
    /// - `right_taps`: The taps of the right line.
    /// - `has_input_mode`: Whether parameter 15 picks the input mode.
    #[allow(clippy::too_many_arguments)]
    fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        ranges: Ranges,
        left_taps: usize,
        right_taps: usize,
        has_input_mode: bool,
    ) -> Self {
        let base = XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::EqualPower);
        // The chorus block has no mid band: it drops writes to parameters 10-16 and the defaults' band does not act
        let eq = InputEQ::new(sample_rate, 5, base.variation.then_some(10));
        // The taps feed back strongly (the flangers' combs) or add up (the celestes), so they read band-limited
        // The chorus law's milder feedback needs it too: through the all-pass read its echoes drift by up to 0.08 ms
        let left = ModulatedLine::new(sample_rate, memory, left_taps, longest_read(), true);
        let right = ModulatedLine::new(sample_rate, memory, right_taps, longest_read(), true);
        Self {
            chorus_block_late: if base.variation { 0.0 } else { 1.0 },
            base,
            eq,
            lfo: Lfo::new(sample_rate),
            left,
            right,
            stereo: false,
            feedback: 0.0,
            has_input_mode,
        }
    }

    fn clear(&mut self) {
        self.eq.clear();
        self.left.clear();
        self.right.clear();
        self.lfo.phase = LFO_START;
    }

    /// Returns the delay where the sweeps start, in 44.1 kHz samples, for the type's taps (TS calls `updateTaps` with it).
    fn update(&mut self) -> f64 {
        let base = &self.base;
        self.eq.set(&base.parameters);
        self.lfo.set_rate(lfo_frequency(base.p(0)));
        let stereo = !self.has_input_mode || base.p(14) == 1;
        // The right line starts from silence when the mode turns stereo
        if stereo && !self.stereo {
            self.right.clear();
        }
        self.stereo = stereo;
        1.0 + offset_samples(base.p(3))
    }
}

/// What sets a chorus or a flanger apart in the chorus program.
struct ChorusLaw {
    ranges: fn() -> Ranges,
    /// The sweep in 44.1 kHz samples of the LFO depth parameter.
    sweep: fn(i32) -> f64,
    /// The feedback gain of the feedback level parameter.
    feedback: fn(i32) -> f64,
    /// The gain of a tap against the line.
    level: f64,
    /// Whether parameter 15 picks the input mode. Without it the type is always stereo.
    has_input_mode: bool,
    /// Whether parameter 14 sets the right tap's lead (the LFO phase difference). Without it the lead is half a
    /// cycle.
    phase_difference: bool,
}

/// The chorus law: sweeps up to 23.2 ms, feedback up to 0.72, the right tap half a cycle from the left, the input
/// mode from parameter 15. A tap is 3 dB above the line (+3 dB against THRU, the type that passes its input
/// unchanged, for a centered source).
static CHORUS_LAW: ChorusLaw = ChorusLaw {
    ranges: chorus_ranges,
    sweep: chorus_sweep,
    feedback: chorus_feedback,
    level: MODULATION_TAP_LEVEL,
    has_input_mode: true,
    phase_difference: false,
};

/// The flanger law: sweeps up to 11.6 ms, feedback up to 0.96, the right tap's lead from parameter 14 (3 degrees
/// per step), always stereo (the MU2000 has no input mode on its flangers, GM FLANGER included). The offset reaches
/// 50 ms (the S-YXG50 stops at 6.3 ms). A tap is at the line's level (MU2000 measurement).
static FLANGER_LAW: ChorusLaw = ChorusLaw {
    ranges: || input_eq_ranges(ranges(&[(2, 1, 127), (9, 1, 127), (13, 4, 124)]), 5, Some(10)),
    sweep: flanger_sweep,
    feedback: feedback_gain,
    level: 1.0,
    has_input_mode: false,
    phase_difference: true,
};

/// The chorus and flanger program: one tap per side on a triangle sweep (a constant detune that flips each half
/// cycle), the right one at another point of the LFO cycle. The feedback comes from the left tap (and in the stereo
/// mode the right line from the right tap). The type's law (`CHORUS_LAW` or `FLANGER_LAW`) sets the rest.
pub struct XGChorusProgram {
    chorus: XGChorusBase,
    law: &'static ChorusLaw,
    /// How far the right tap leads the left in LFO phase units (2 per cycle, so 1 is half a cycle).
    right_lead: f64,
}

impl XGChorusProgram {
    /// `law` is the chorus or the flanger law.
    fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        law: &'static ChorusLaw,
    ) -> Self {
        // The left line has a second tap for the right side in the mono mode
        let ranges = (law.ranges)();
        let mut effect = Self {
            chorus: XGChorusBase::new(sample_rate, memory, block, defaults, ranges, 2, 1, law.has_input_mode),
            law,
            right_lead: 1.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGChorusProgram {
    xg_effect_base!(chorus.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let right_lead = self.right_lead;
        let XGChorusBase { base, eq, lfo, left, right, stereo, feedback, .. } = &mut self.chorus;
        let (dry, feedback, stereo) = (base.dry, *feedback, *stereo);
        let wet = base.wet * self.law.level;
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let phase = lfo.process();
            let left_sweep = phase.abs();
            let right_sweep = wrap_phase(phase + right_lead).abs();
            let tap_l;
            let tap_r;
            if stereo {
                left.position[0] = left_sweep;
                right.position[0] = right_sweep;
                left.read(1);
                right.read(1);
                tap_l = left.output[0];
                tap_r = right.output[0];
                left.write(l + feedback * tap_l);
                right.write(r + feedback * tap_r);
            } else {
                left.position[0] = left_sweep;
                left.position[1] = right_sweep;
                left.read(2);
                tap_l = left.output[0];
                tap_r = left.output[1];
                left.write(0.5 * (l + r) + feedback * tap_l);
            }
            output_left[i] = (l * dry + tap_l * wet) as f32;
            output_right[i] = (r * dry + tap_r * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.chorus.clear();
    }

    fn update(&mut self) {
        let base = self.chorus.update();
        let c = &mut self.chorus;
        let law = self.law;
        let sweep = (law.sweep)(c.base.p(1));
        c.left.set_tap(0, base, sweep, 0.0);
        c.left.set_tap(1, base + c.chorus_block_late, sweep, 0.0);
        c.right.set_tap(0, base + c.chorus_block_late, sweep, 0.0);
        c.feedback = (law.feedback)(c.base.p(2));
        self.right_lead = if law.phase_difference { phase_lead(c.base.p(13)) } else { 1.0 };
    }
}

/// CHORUS 1 (`41 00`).
/// Parameters: 1 LFO frequency, 2 LFO depth, 3 feedback level, 4 delay offset, 6-9 input EQ (low and high shelf),
/// 10 Dry/Wet, 11-13 EQ mid frequency, gain and width, 15 input mode (mono, stereo).
pub struct XGChorus1;

impl XGChorus1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [6, 54, 77, 106, 0, 28, 64, 46, 64, 64, 46, 64, 10, 0, 0, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &CHORUS_LAW)
    }
}

/// CHORUS 2 (`41 01`), parameters as CHORUS 1.
pub struct XGChorus2;

impl XGChorus2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [8, 63, 64, 30, 0, 28, 62, 42, 58, 64, 46, 64, 10, 0, 0, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &CHORUS_LAW)
    }
}

/// CHORUS 4 (`41 08`), parameters as CHORUS 1, stereo by default.
pub struct XGChorus4;

impl XGChorus4 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [9, 32, 69, 104, 0, 28, 64, 46, 64, 64, 46, 64, 10, 0, 1, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &CHORUS_LAW)
    }
}

/// GM CHORUS 1 (`41 03`, chorus block only), parameters as CHORUS 1.
pub struct XGGMChorus1;

impl XGGMChorus1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [9, 10, 64, 109, 0, 28, 64, 46, 64, 64, 46, 64, 10, 0, 0, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &CHORUS_LAW)
    }
}

/// GM CHORUS 2 (`41 04`, chorus block only), parameters as CHORUS 1.
pub struct XGGMChorus2;

impl XGGMChorus2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [26, 34, 67, 105, 0, 28, 64, 46, 64, 64, 46, 64, 10, 0, 0, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &CHORUS_LAW)
    }
}

/// GM CHORUS 3 (`41 05`, chorus block only), parameters as CHORUS 1.
pub struct XGGMChorus3;

impl XGGMChorus3 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [9, 34, 69, 105, 0, 28, 64, 46, 66, 64, 46, 64, 10, 0, 0, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &CHORUS_LAW)
    }
}

/// GM CHORUS 4 (`41 06`, chorus block only), parameters as CHORUS 1.
pub struct XGGMChorus4;

impl XGGMChorus4 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [26, 29, 75, 102, 0, 28, 64, 46, 64, 64, 46, 64, 10, 0, 0, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &CHORUS_LAW)
    }
}

/// FB CHORUS (`41 07`, chorus block only), parameters as CHORUS 1.
pub struct XGFBChorus;

impl XGFBChorus {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [6, 43, 107, 111, 0, 28, 64, 46, 64, 64, 46, 64, 10, 0, 0, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &CHORUS_LAW)
    }
}

/// FLANGER 1 (`43 00`).
/// Parameters: 1 LFO frequency, 2 LFO depth, 3 feedback level, 4 delay offset, 6-9 input EQ (low and high shelf),
/// 10 Dry/Wet, 11-13 EQ mid frequency, gain and width, 14 LFO phase difference.
pub struct XGFlanger1;

impl XGFlanger1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [14, 14, 104, 2, 0, 28, 64, 46, 64, 96, 40, 64, 10, 4, 1, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &FLANGER_LAW)
    }
}

/// FLANGER 2 (`43 01`), parameters as FLANGER 1.
pub struct XGFlanger2;

impl XGFlanger2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [32, 17, 26, 2, 0, 28, 64, 46, 60, 96, 40, 64, 10, 4, 1, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &FLANGER_LAW)
    }
}

/// FLANGER 3 (`43 08`), parameters as FLANGER 1.
pub struct XGFlanger3;

impl XGFlanger3 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [4, 109, 109, 2, 0, 28, 64, 46, 64, 127, 40, 64, 10, 4, 1, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &FLANGER_LAW)
    }
}

/// GM FLANGER (`43 07`, chorus block only), parameters as FLANGER 1. Stereo like the other flangers on the MU2000
/// (the S-YXG50 sums it to mono).
pub struct XGGMFlanger;

impl XGGMFlanger {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGChorusProgram {
        const DEFAULTS: Parameters = [3, 21, 120, 1, 0, 28, 64, 46, 64, 96, 40, 64, 10, 4, 0, 0];
        XGChorusProgram::new(sample_rate, memory, block, DEFAULTS, &FLANGER_LAW)
    }
}

/// CHORUS 3 (`41 02`): on the MU2000 two taps per side, unlike the S-YXG50's one. Each side has a triangle tap and
/// a sine tap half a cycle from it. The sine sweeps about 0.64 of the triangle's sweep around its middle, the
/// triangle adds a margin of whole samples on both ends (both fitted to the MU2000 per depth value, 122 of 127
/// values exact and the rest a sample off, the triangle's sweep within a sample of the chorus law). In the
/// variation and insertion blocks the left sine sits one sample earlier than the right one, in the chorus block
/// they sit together. The left pair runs a third of a cycle after the LFO start, the right pair a third before. The
/// feedback takes both taps of a side at half the flangers' law each, the left pair into the left (or mono) line,
/// the right pair into the right line. Each tap is 0.4 dB above the line (`CHORUS_3_TAP_LEVEL`). The tap layout and
/// the feedback are MU2000 measurements.
/// Parameters as CHORUS 1.
pub struct XGChorus3 {
    chorus: XGChorusBase,
}

impl XGChorus3 {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [4, 44, 64, 110, 0, 28, 64, 46, 66, 64, 46, 64, 10, 0, 0, 0];
        // Mono: left triangle, left sine, right triangle, right sine on the left line
        let mut effect = Self {
            chorus: XGChorusBase::new(sample_rate, memory, block, defaults, chorus_ranges(), 4, 2, true),
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGChorus3 {
    xg_effect_base!(chorus.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let XGChorusBase { base, eq, lfo, left, right, stereo, feedback, .. } = &mut self.chorus;
        let (dry, feedback, stereo) = (base.dry, *feedback, *stereo);
        let wet = base.wet * CHORUS_3_TAP_LEVEL;
        // A third of a cycle is 2/3 of a phase unit, the sine taps a further half cycle
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let phase = lfo.process();
            let left_phase = wrap_phase(phase + 2.0 / 3.0);
            let right_phase = wrap_phase(phase - 2.0 / 3.0);
            let left_triangle = left_phase.abs();
            let left_sine = raised_cosine(wrap_phase(left_phase + 1.0));
            let right_triangle = right_phase.abs();
            let right_sine = raised_cosine(wrap_phase(right_phase + 1.0));
            let wet_l;
            let wet_r;
            if stereo {
                left.position[0] = left_triangle;
                left.position[1] = left_sine;
                right.position[0] = right_triangle;
                right.position[1] = right_sine;
                left.read(2);
                right.read(2);
                wet_l = left.output[0] + left.output[1];
                wet_r = right.output[0] + right.output[1];
                left.write(l + feedback * wet_l);
                right.write(r + feedback * wet_r);
            } else {
                left.position[0] = left_triangle;
                left.position[1] = left_sine;
                left.position[2] = right_triangle;
                left.position[3] = right_sine;
                left.read(4);
                wet_l = left.output[0] + left.output[1];
                wet_r = left.output[2] + left.output[3];
                left.write(0.5 * (l + r) + feedback * wet_l);
            }
            output_left[i] = (l * dry + wet_l * wet) as f32;
            output_right[i] = (r * dry + wet_r * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.chorus.clear();
    }

    fn update(&mut self) {
        let base = self.chorus.update();
        let c = &mut self.chorus;
        let depth = c.base.p(1);
        // Fitted to the MU2000 per depth value. The sine sweeps 657/1024 of the chorus sweep.
        // The margin adds about 1.45 samples per step at each end of the triangle's sweep.
        // The divisor 128 and the offsets 0.09 and 0.46 come from the fit.
        // With 127 the triangle's sweep would be up to 4 samples off the chorus sweep, with 128 it is at most one off.
        let sine_sweep = ((657 * depth) as f64 / 127.0 + 0.09).floor();
        let margin = ((185 * depth) as f64 / 128.0 + 0.46).floor();
        let sweep = sine_sweep + 2.0 * margin;
        // The variation's left sine tap reads a sample earlier than the chorus block's
        let early = if c.base.variation { 1.0 } else { 0.0 };
        c.left.set_tap(0, base, sweep, 0.0);
        c.left.set_tap(1, base - early + margin, sine_sweep, 0.0);
        c.left.set_tap(2, base, sweep, 0.0);
        c.left.set_tap(3, base + margin, sine_sweep, 0.0);
        c.right.set_tap(0, base, sweep, 0.0);
        c.right.set_tap(1, base + margin, sine_sweep, 0.0);
        c.feedback = feedback_gain(c.base.p(2)) / 2.0;
    }
}

/// The celeste program: three taps on sine sweeps (`raised_cosine`). The variation and insertion blocks use the
/// bent triangle (`bent_triangle`) instead, the S-YXG50 the plain triangle. A is on the left at the LFO, B on the
/// right a third of a cycle ahead, C on both sides a third behind and 64 samples later (`CELESTE_C_LATE`), as
/// measured on the MU2000. In the stereo mode the left line holds A and C, the right line B and C. The feedback
/// follows the chorus law, from A (and B into the right line). Each tap is 1.2 dB under the line
/// (`CELESTE_TAP_LEVEL`, -1.6 dB against the S-YXG50).
pub struct XGCelesteProgram {
    chorus: XGChorusBase,
}

impl XGCelesteProgram {
    fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock, defaults: Parameters) -> Self {
        // A and C on the left line, B and C on the right, in the mono mode B on the left line too
        let mut effect = Self {
            chorus: XGChorusBase::new(sample_rate, memory, block, defaults, chorus_ranges(), 3, 2, true),
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGCelesteProgram {
    xg_effect_base!(chorus.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let XGChorusBase { base, eq, lfo, left, right, stereo, feedback, .. } = &mut self.chorus;
        let (dry, feedback, stereo) = (base.dry, *feedback, *stereo);
        let wet = base.wet * CELESTE_TAP_LEVEL;
        // The chorus block's program sweeps on the sine, the variation's on the bent triangle
        let curve = if base.variation { bent_triangle } else { raised_cosine };
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let phase = lfo.process();
            let a = curve(phase);
            let b = curve(wrap_phase(phase + 2.0 / 3.0));
            let c = curve(wrap_phase(phase - 2.0 / 3.0));
            let wet_l;
            let wet_r;
            if stereo {
                left.position[0] = a;
                left.position[1] = c;
                right.position[0] = b;
                right.position[1] = c;
                left.read(2);
                right.read(2);
                wet_l = left.output[0] + left.output[1];
                wet_r = right.output[0] + right.output[1];
                left.write(l + feedback * left.output[0]);
                right.write(r + feedback * right.output[0]);
            } else {
                left.position[0] = a;
                left.position[1] = c;
                left.position[2] = b;
                left.read(3);
                wet_l = left.output[0] + left.output[1];
                wet_r = left.output[2] + left.output[1];
                left.write(0.5 * (l + r) + feedback * left.output[0]);
            }
            output_left[i] = (l * dry + wet_l * wet) as f32;
            output_right[i] = (r * dry + wet_r * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.chorus.clear();
    }

    fn update(&mut self) {
        let base = self.chorus.update();
        let c = &mut self.chorus;
        let sweep = chorus_sweep(c.base.p(1));
        c.left.set_tap(0, base, sweep, 0.0);
        c.left.set_tap(1, base + CELESTE_C_LATE, sweep, 0.0);
        c.left.set_tap(2, base + c.chorus_block_late, sweep, 0.0);
        c.right.set_tap(0, base + c.chorus_block_late, sweep, 0.0);
        c.right.set_tap(1, base + CELESTE_C_LATE, sweep, 0.0);
        c.feedback = chorus_feedback(c.base.p(2));
    }
}

/// CELESTE 1 (`42 00`), parameters as CHORUS 1. The mid band defaults to +4 dB at 2 kHz.
pub struct XGCeleste1;

impl XGCeleste1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGCelesteProgram {
        const DEFAULTS: Parameters = [12, 32, 64, 0, 0, 28, 64, 46, 64, 127, 40, 68, 10, 0, 0, 0];
        XGCelesteProgram::new(sample_rate, memory, block, DEFAULTS)
    }
}

/// CELESTE 2 (`42 01`), parameters as CHORUS 1.
pub struct XGCeleste2;

impl XGCeleste2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGCelesteProgram {
        const DEFAULTS: Parameters = [28, 18, 90, 2, 0, 28, 62, 42, 60, 84, 40, 68, 10, 0, 0, 0];
        XGCelesteProgram::new(sample_rate, memory, block, DEFAULTS)
    }
}

/// CELESTE 3 (`42 02`), parameters as CHORUS 1.
pub struct XGCeleste3;

impl XGCeleste3 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGCelesteProgram {
        const DEFAULTS: Parameters = [4, 63, 44, 2, 0, 28, 64, 46, 68, 127, 40, 68, 10, 0, 0, 0];
        XGCelesteProgram::new(sample_rate, memory, block, DEFAULTS)
    }
}

/// CELESTE 4 (`42 08`), parameters as CHORUS 1, stereo by default.
pub struct XGCeleste4;

impl XGCeleste4 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGCelesteProgram {
        const DEFAULTS: Parameters = [8, 29, 64, 0, 0, 28, 64, 51, 66, 127, 40, 68, 10, 0, 1, 0];
        XGCelesteProgram::new(sample_rate, memory, block, DEFAULTS)
    }
}
