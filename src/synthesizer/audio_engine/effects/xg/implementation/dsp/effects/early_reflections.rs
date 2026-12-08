//! The early reflection program, which the MU2000 runs for EARLY REF 1/2, GATE REVERB, REVERSE GATE and KARAOKE
//! 1-3. The average of both inputs goes through a high pass and a low pass, two input density stages and into a
//! reflection line. In the early reflections and gate reverbs the line holds a pattern of reflections (`PATTERNS`),
//! which sum into a left and a right group. Each side hears its own group and the other one a short cross delay
//! later, then an output density stage. The last reflection feeds back through the High Damp low pass. The karaoke
//! types read a single echo from the line instead (`XGKaraokeEffect`).
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/early_reflections.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, Ranges, XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::{FirstOrderFilter, prototype_corner};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::diffuser::Diffuser;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::tapped_line::{BandLimited, TappedLine, TappedLineOptions};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{
    LIVENESS_SHIFTS, XG_GRID_RATE, cross_delay, eq_frequency, feedback_gain, high_damp_corner, initial_delay,
    karaoke_delay, reflection_gain, room_scaled,
};

/// A reflection pattern: pairs of the delay at room size 1.0 (44.1 kHz samples) and the level index, which
/// `reflection_gain` turns into a gain after the liveness shift (255, the strongest, gives about -6 dB, lower
/// indexes fall off along the reverb decay curve, a negative index inverts the reflection). Even reflections go to
/// the left, odd ones to the right, the last one feeds back. The MU2000 has 18 per pattern (15 in GATE REVERB's),
/// the S-YXG50 the first 14 (the last 14 of the reverse ones). The patterns come from dumps of the MU2000's
/// reflection program.
type Pattern = &'static [(i32, i32)];

/// The reflection patterns by index: EARLY REF 1/2 use 0-5, GATE REVERB 6-7 and REVERSE GATE 8-9, and parameter 1
/// picks one of the type's patterns.
#[rustfmt::skip]
static PATTERNS: [Pattern; 10] = [
    // 0: S-H (small hall)
    &[
        (0, 255), (48, 122), (79, 93), (114, 83), (242, -95), (269, 68), (295, 63), (374, 100), (467, -83), (515,
        70), (621, -60), (696, 79), (776, 68), (886, 59), (1001, -62), (1164, 58), (1252, 56), (1358, -53),
    ],
    // 1: L-H (large hall)
    &[
        (0, 255), (97, 132), (202, 108), (321, -100), (485, 92), (696, -88), (868, -84), (1071, 78), (1190, -74),
        (1415, 70), (1631, 66), (1971, 64), (2138, -60), (2257, 62), (2478, 60), (2659, 58), (2989, 56), (3400, 54),
    ],
    // 2: Random
    &[
        (0, 255), (463, 112), (727, 92), (1124, -116), (1345, 78), (1653, 84), (1900, -72), (2204, -88), (2456,
        -64), (2756, -70), (3214, -78), (3519, 70), (3752, 60), (3924, 56), (4136, -60), (4506, -62), (4775, 56),
        (4978, 52),
    ],
    // 3: Reverse
    &[
        (335, 16), (745, -18), (1049, -19), (1248, -22), (1494, 24), (1741, 26), (1869, -28), (2006, -30), (2152,
        34), (2301, 38), (2496, 42), (2610, -48), (2690, 50), (2844, 56), (2994, 65), (3095, -93), (3206, 63),
        (3394, 255),
    ],
    // 4: Plate
    &[
        (17, 48), (26, 53), (44, 52), (61, 57), (74, 58), (88, 56), (97, 66), (132, 69), (149, 72), (167, 80), (185,
        78), (220, 88), (238, 99), (269, 103), (313, 123), (343, 140), (383, 255), (406, 122),
    ],
    // 5: Spring
    &[
        (66, 22), (198, 24), (427, -30), (489, 38), (608, 42), (749, 48), (842, -56), (1014, 68), (1106, 60), (1230,
        -72), (1384, 78), (1499, 117), (1622, 126), (1777, 255), (1878, 114), (1997, 90), (2134, -68), (2259, -66),
    ],
    // 6: Gate A
    &[
        (0, 255), (463, 112), (727, 92), (1124, -116), (1345, 78), (1653, 84), (1900, -72), (2204, -88), (2456,
        -64), (2756, -70), (3214, -78), (3519, 70), (3752, 60), (3924, 56), (4136, -60),
    ],
    // 7: Gate B
    &[
        (0, 255), (463, 112), (727, 92), (1124, -116), (1345, 78), (1653, 84), (1900, -72), (2204, -88), (2456,
        -64), (2756, -70), (3214, -78), (3519, 80), (3752, 68), (3924, 98), (4136, -77),
    ],
    // 8: Reverse gate A
    &[
        (262, 13), (325, -14), (613, -15), (682, -17), (910, 18), (1178, 20), (1348, -22), (1444, -24), (1656, 26),
        (1962, 28), (2127, 31), (2270, -34), (2488, 37), (2663, 41), (2844, 46), (3056, -51), (3299, 58), (3741,
        255),
    ],
    // 9: Reverse gate B
    &[
        (335, 15), (745, -17), (1049, -18), (1248, -20), (1494, 23), (1741, 25), (1869, -27), (2006, -29), (2152,
        33), (2301, 36), (2496, 40), (2610, -46), (2690, 47), (2844, 53), (2994, 60), (3095, -81), (3206, 79),
        (3394, 105),
    ],
];

/// The most reflections of a pattern.
const REFLECTIONS: usize = 18;

/// A set of density stages: the two input stages and the left and right output stages, each its delay in 44.1 kHz
/// samples and its allpass gain. The sets come from dumps of the MU2000's reflection program. Some of their stages
/// are the reverbs' too (KARAOKE's are ROOM's input and left output stages, the plate set has three of PLATE's
/// output stages), as the MU2000's programs reuse them. We keep a table per set as the dumps have it, so a new
/// measurement of one program does not move the other.
type StageSet = [(f64, f64); 4];

const STAGES_PLATE: StageSet = [(864.0, 0.54), (253.0, 0.567), (380.0, 0.633), (385.0, 0.628)];
const STAGES_LARGE: StageSet = [(864.0, 0.54), (935.0, 0.613), (626.0, 0.721), (630.0, 0.719)];
const STAGES_SMALL: StageSet = [(253.0, 0.567), (485.0, 0.57), (308.0, 0.584), (315.0, 0.559)];
const STAGES_KARAOKE: StageSet = [(485.0, 0.608), (603.0, 0.56), (212.0, 0.622), (327.0, 0.627)];

/// The stage set of each pattern, in the order of `PATTERNS`.
static ER_STAGES: [StageSet; 10] = [
    STAGES_SMALL, // S-H
    STAGES_LARGE, // L-H
    STAGES_PLATE, // Random
    STAGES_SMALL, // Reverse
    STAGES_PLATE, // Plate
    STAGES_PLATE, // Spring
    STAGES_PLATE, // Gate A
    STAGES_PLATE, // Gate B
    STAGES_PLATE, // Reverse gate A
    STAGES_PLATE, // Reverse gate B
];

/// The longest density stage of any set. Every stage is sized for it, as the pattern (parameter 1) moves EARLY REF
/// 1 and 2 between the sets.
/// Equivalent to: LONGEST_STAGE
fn longest_stage() -> f64 {
    [STAGES_PLATE, STAGES_LARGE, STAGES_SMALL, STAGES_KARAOKE]
        .iter()
        .flatten()
        .fold(0.0, |longest, stage| stage.0.max(longest))
}

/// The longest reflection: the longest delay of any pattern (the Random one's last) at room size 7.0 after the
/// longest initial delay.
/// Equivalent to: LONGEST_REFLECTION
fn longest_reflection() -> f64 {
    let longest = PATTERNS
        .iter()
        .flat_map(|pattern| pattern.iter())
        .fold(0, |longest, reflection| reflection.0.max(longest));
    initial_delay(127) + room_scaled(longest, 44)
}

/// The longest cross delay between the reflection groups.
/// Equivalent to: LONGEST_CROSS
fn longest_cross() -> f64 {
    cross_delay(10)
}

/// The MU2000's reflection program puts its wet signal out one 44.1 kHz sample after the dry one (it reads the
/// previous sample's stage output). The output taps carry that sample, the feedback reads the line without it.
const WET_LAG: f64 = 1.0;

/// The base of the early reflection program, shared by the early reflections, the gate reverbs and the karaoke
/// types: the input filters, the density stages, the reflection line and its feedback low pass. Dry/Wet is the
/// balance law.
struct XGReflectionProgram {
    base: XGEffectBase,
    high_pass: FirstOrderFilter,
    low_pass: FirstOrderFilter,
    input_stage1: Diffuser,
    input_stage2: Diffuser,
    output_stage_left: Diffuser,
    output_stage_right: Diffuser,
    damping: FirstOrderFilter,
    /// The reflection line: tap 0 feeds back, the others are the output taps (with the wet lag).
    line: TappedLine,
}

impl XGReflectionProgram {
    /// - `taps`: The taps of the reflection line.
    /// - `longest`: Its longest tap, in 44.1 kHz samples.
    /// - `band_limited`: Whether the reflection line and the stages read band-limited.
    #[allow(clippy::too_many_arguments)]
    fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        ranges: Ranges,
        taps: usize,
        longest: f64,
        band_limited: bool,
    ) -> Self {
        let base = XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::Balance);
        let mut stage = || Diffuser::new(sample_rate, memory, longest_stage(), band_limited);
        Self {
            base,
            high_pass: FirstOrderFilter::new(sample_rate),
            low_pass: FirstOrderFilter::new(sample_rate),
            input_stage1: stage(),
            input_stage2: stage(),
            output_stage_left: stage(),
            output_stage_right: stage(),
            damping: FirstOrderFilter::new(sample_rate),
            line: TappedLine::new(
                sample_rate,
                memory,
                taps,
                longest,
                TappedLineOptions {
                    later: &[],
                    band_limited: BandLimited::All(band_limited),
                },
            ),
        }
    }

    /// The average of both inputs through the input filters and the input stages (inline in both TS `render`s).
    #[inline]
    fn input(&mut self, left: f32, right: f32) -> f64 {
        let x = self.high_pass.process(0.5 * (left as f64 + right as f64));
        self.input_stage2
            .process(self.input_stage1.process(self.low_pass.process(x)))
    }

    fn clear(&mut self) {
        self.high_pass.clear();
        self.low_pass.clear();
        self.input_stage1.clear();
        self.input_stage2.clear();
        self.output_stage_left.clear();
        self.output_stage_right.clear();
        self.damping.clear();
        self.line.clear();
    }

    /// Sets the filters and the stages shared by every type.
    /// - `high_pass`: The HPF parameter.
    /// - `low_pass`: The LPF parameter.
    /// - `stages`: The type's stages.
    /// - `density`: 0-3: 3 all stages, 2 without the first input stage, 1 only the output stages, 0 none.
    /// - `same_output_delays`: Whether the right output stage takes the left one's delay (Diffusion 0 in the early
    ///   reflections).
    fn update_common(
        &mut self,
        high_pass: i32,
        low_pass: i32,
        stages: &StageSet,
        density: i32,
        same_output_delays: bool,
    ) {
        self.high_pass.set_high_pass(eq_frequency(high_pass), 1.0);
        self.low_pass.set_low_pass(eq_frequency(low_pass), 1.0);
        self.input_stage1.set(stages[0].0, stages[0].1, density >= 3);
        self.input_stage2.set(stages[1].0, stages[1].1, density >= 2);
        self.output_stage_left.set(stages[2].0, stages[2].1, density >= 1);
        self.output_stage_right.set(
            if same_output_delays { stages[2].0 } else { stages[3].0 },
            stages[3].1,
            density >= 1,
        );
    }
}

/// The base of EARLY REF 1/2, GATE REVERB and REVERSE GATE: a pattern of reflections scaled by the room size after
/// the initial delay, its gains set by the liveness.
/// Parameters: 1 type (pattern), 2 room size (0.1-7.0), 3 diffusion (the delay between the groups), 4 initial delay
/// (up to 200 ms), 5 feedback level, 6 HPF, 7 LPF, 10 Dry/Wet, 11 liveness, 12 density, 13 High Damp of the
/// feedback.
pub struct XGEarlyReflectionEffect {
    program: XGReflectionProgram,
    /// The index in `PATTERNS` of the type's pattern 0.
    pattern_offset: usize,
    /// Each reflection's gain (0 past the pattern's end).
    gains: [f64; REFLECTIONS],
    /// The left group delayed for the right side and the right group for the left side.
    cross_left: TappedLine,
    cross_right: TappedLine,
    /// How many reflections the pattern has (GATE REVERB's have fewer than the most).
    reflection_count: usize,
    feedback: f64,
}

/// The ranges of the early reflection types. EARLY REF 1/2 have six patterns, the gates two (`last_pattern`).
/// Equivalent to: ER_RANGES, GATE_RANGES
fn er_ranges(last_pattern: i16) -> Ranges {
    ranges(&[
        (0, 0, last_pattern),
        (1, 0, 44),
        (2, 0, 10),
        (4, 1, 127),
        (5, 0, 52),
        (6, 34, 60),
        (9, 1, 127),
        (10, 0, 10),
        (11, 0, 3),
        (12, 1, 10),
    ])
}

impl XGEarlyReflectionEffect {
    fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        ranges: Ranges,
        pattern_offset: usize,
    ) -> Self {
        // The last reflection without the wet lag for the feedback, then the reflections, read band-limited
        // Small rooms put them a few samples apart, where they add up coherently
        // The all-pass read's phase drift in the top octave would move a group's level there (up to 3 dB at 48 kHz)
        // The stages read band-limited too, as the reflections show their echoes one by one
        let program = XGReflectionProgram::new(
            sample_rate,
            memory,
            block,
            defaults,
            ranges,
            REFLECTIONS + 1,
            longest_reflection() + WET_LAG,
            true,
        );
        // The cross delays add each group to the other one's, band-limited like the reflections
        let mut cross = || {
            TappedLine::new(
                sample_rate,
                memory,
                1,
                longest_cross(),
                TappedLineOptions {
                    later: &[],
                    band_limited: BandLimited::All(true),
                },
            )
        };
        let mut effect = Self {
            program,
            pattern_offset,
            gains: [0.0; REFLECTIONS],
            cross_left: cross(),
            cross_right: cross(),
            reflection_count: REFLECTIONS,
            feedback: 0.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGEarlyReflectionEffect {
    xg_effect_base!(program.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let (feedback, reflection_count) = (self.feedback, self.reflection_count);
        let Self { program, gains, cross_left, cross_right, .. } = self;
        let (dry, wet) = (program.base.dry, program.base.wet);
        for i in 0..sample_count {
            let x = program.input(input_left[i], input_right[i]);
            program.line.read();
            let back = program.damping.process(program.line.output[0]);
            program.line.write(x + feedback * back);
            let taps = &program.line.output;
            let mut left = 0.0;
            let mut right = 0.0;
            // Tap k + 1 holds reflection k, tap 0 is the feedback
            // TS reads past the end of GATE REVERB's 15 reflections, where the gain is 0
            for k in (0..reflection_count).step_by(2) {
                left += gains[k] * taps[k + 1];
                right += gains[k + 1] * taps[k + 2];
            }
            cross_left.read();
            cross_right.read();
            cross_left.write(left);
            cross_right.write(right);
            let wet_left = program.output_stage_left.process(left + cross_right.output[0]);
            let wet_right = program.output_stage_right.process(right + cross_left.output[0]);
            output_left[i] = (input_left[i] as f64 * dry + wet_left * wet) as f32;
            output_right[i] = (input_right[i] as f64 * dry + wet_right * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.program.clear();
        self.cross_left.clear();
        self.cross_right.clear();
    }

    fn update(&mut self) {
        let p = self.program.base.parameters.map(i32::from);
        let pattern_index = self.pattern_offset + p[0] as usize;
        let pattern = PATTERNS[pattern_index];
        let initial = initial_delay(p[3]);
        let shift = LIVENESS_SHIFTS[p[10] as usize];
        let count = pattern.len();
        let last = initial + room_scaled(pattern[count - 1].0, p[1]);
        self.reflection_count = count;
        // The missing reflections of a GATE REVERB pattern are not read, their gains are 0
        let line = &mut self.program.line;
        line.set_read_count(1 + count);
        self.gains.fill(0.0);
        for (k, &(delay, level)) in pattern.iter().enumerate() {
            line.set_tap(k + 1, initial + room_scaled(delay, p[1]) + WET_LAG);
            self.gains[k] = level.signum() as f64 * reflection_gain(level.abs() + shift);
        }
        line.set_tap(0, last);
        self.cross_left.set_tap(0, cross_delay(p[2] as usize));
        self.cross_right.set_tap(0, cross_delay(p[2] as usize));
        self.feedback = feedback_gain(p[4]);
        let program = &mut self.program;
        program
            .damping
            .set_low_pass(high_damp_corner(p[12], program.base.sample_rate), 1.0);
        program.update_common(p[5], p[6], &ER_STAGES[pattern_index], p[11], p[2] == 0);
    }
}

/// EARLY REF 1 (`09 00`): the early reflections of a room without its reverb, six patterns (S-H, L-H, Random,
/// Reverse, Plate, Spring).
pub struct XGEarlyReflection1;

impl XGEarlyReflection1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGEarlyReflectionEffect {
        const DEFAULTS: Parameters = [0, 19, 5, 16, 64, 0, 46, 0, 0, 32, 5, 0, 10, 0, 0, 0];
        XGEarlyReflectionEffect::new(sample_rate, memory, block, DEFAULTS, er_ranges(5), 0)
    }
}

/// EARLY REF 2 (`09 01`): EARLY REF 1 with other defaults.
pub struct XGEarlyReflection2;

impl XGEarlyReflection2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGEarlyReflectionEffect {
        const DEFAULTS: Parameters = [2, 7, 10, 16, 64, 3, 46, 0, 0, 32, 5, 2, 10, 0, 0, 0];
        XGEarlyReflectionEffect::new(sample_rate, memory, block, DEFAULTS, er_ranges(5), 0)
    }
}

/// GATE REVERB (`0A 00`): a flat burst of 15 reflections that stops at once, two patterns.
pub struct XGGateReverb;

impl XGGateReverb {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGEarlyReflectionEffect {
        const DEFAULTS: Parameters = [0, 15, 6, 2, 64, 0, 44, 0, 0, 32, 4, 3, 10, 0, 0, 0];
        XGEarlyReflectionEffect::new(sample_rate, memory, block, DEFAULTS, er_ranges(1), 6)
    }
}

/// REVERSE GATE (`0B 00`): a burst that rises to its last reflection, two patterns.
pub struct XGReverseGate;

impl XGReverseGate {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGEarlyReflectionEffect {
        const DEFAULTS: Parameters = [1, 19, 8, 3, 64, 0, 47, 0, 0, 32, 6, 3, 10, 0, 0, 0];
        XGEarlyReflectionEffect::new(sample_rate, memory, block, DEFAULTS, er_ranges(1), 8)
    }
}

/// The longest karaoke echo (400 ms).
/// Equivalent to: LONGEST_ECHO
fn longest_echo() -> f64 {
    karaoke_delay(127)
}

/// The base of KARAOKE 1-3: the reflection program with a single echo at half level on both sides, fed back through
/// a fixed low pass at 11.025 kHz (the average of two 44.1 kHz samples), both from the dump of the MU2000's
/// reflection program. The hidden density (parameter 11) is fixed by the type: KARAOKE 1 spreads the echo with the
/// second input stage and both output stages, KARAOKE 2 only with the output stages, KARAOKE 3 not at all.
/// Parameters: 1 delay time (0.1-400 ms), 2 feedback level, 3 HPF, 4 LPF, 10 Dry/Wet.
pub struct XGKaraokeEffect {
    program: XGReflectionProgram,
}

impl XGKaraokeEffect {
    /// `density` is the type's hidden density (parameter 11).
    fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        density: i16,
    ) -> Self {
        // The ranges of the karaoke types (KARAOKE_RANGES). Parameter 11 is the hidden density, fixed by the type.
        let ranges = ranges(&[
            (1, 1, 127),
            (2, 0, 52),
            (3, 34, 60),
            (9, 1, 127),
            (10, density, density),
        ]);
        // The echo for the feedback, then the same with the wet lag for the output
        let longest = longest_echo() + WET_LAG;
        let mut effect = Self {
            program: XGReflectionProgram::new(sample_rate, memory, block, defaults, ranges, 2, longest, false),
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGKaraokeEffect {
    xg_effect_base!(program.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let program = &mut self.program;
        let (dry, wet) = (program.base.dry, program.base.wet);
        for i in 0..sample_count {
            let x = program.input(input_left[i], input_right[i]);
            program.line.read();
            // The damping low pass carries the feedback gain as its DC gain
            let back = program.damping.process(program.line.output[0]);
            program.line.write(x + back);
            let half = 0.5 * program.line.output[1];
            let wet_left = program.output_stage_left.process(half);
            let wet_right = program.output_stage_right.process(half);
            output_left[i] = (input_left[i] as f64 * dry + wet_left * wet) as f32;
            output_right[i] = (input_right[i] as f64 * dry + wet_right * wet) as f32;
        }
    }

    fn clear(&mut self) {
        self.program.clear();
    }

    fn update(&mut self) {
        let program = &mut self.program;
        let p = program.base.parameters.map(i32::from);
        program.line.set_tap(0, karaoke_delay(p[0]));
        program.line.set_tap(1, karaoke_delay(p[0]) + WET_LAG);
        program.damping.set_low_pass(
            prototype_corner(11_025.0, program.base.sample_rate, XG_GRID_RATE),
            feedback_gain(p[1]),
        );
        // The output stages keep their own delays
        program.update_common(p[2], p[3], &STAGES_KARAOKE, p[10], false);
    }
}

/// KARAOKE 1 (`14 00`): a 200 ms echo, -6 dB per repeat.
pub struct XGKaraoke1;

impl XGKaraoke1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGKaraokeEffect {
        const DEFAULTS: Parameters = [63, 97, 0, 48, 0, 0, 0, 0, 0, 64, 2, 0, 0, 0, 0, 0];
        XGKaraokeEffect::new(sample_rate, memory, block, DEFAULTS, 2)
    }
}

/// KARAOKE 2 (`14 01`): a 173 ms echo, -4 dB per repeat.
pub struct XGKaraoke2;

impl XGKaraoke2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGKaraokeEffect {
        const DEFAULTS: Parameters = [55, 105, 0, 50, 0, 0, 0, 0, 0, 64, 1, 0, 0, 0, 0, 0];
        XGKaraokeEffect::new(sample_rate, memory, block, DEFAULTS, 1)
    }
}

/// KARAOKE 3 (`14 02`): a 136 ms echo (no output stages, so both sides are the same), -3 dB per repeat, with a 100
/// Hz high pass.
pub struct XGKaraoke3;

impl XGKaraoke3 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGKaraokeEffect {
        const DEFAULTS: Parameters = [43, 110, 14, 53, 0, 0, 0, 0, 0, 64, 0, 0, 0, 0, 0, 0];
        XGKaraokeEffect::new(sample_rate, memory, block, DEFAULTS, 0)
    }
}
