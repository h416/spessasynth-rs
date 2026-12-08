//! The XG reverb types: HALL, ROOM, STAGE, PLATE, their GM2 aliases and the shaped rooms (WHITE ROOM, TUNNEL,
//! CANYON, BASEMENT), all on one program. The input goes through a high pass and a low pass into a pre delay line.
//! The pre delay end, the read at the initial plus the reverb delay, feeds back into the line and goes on through
//! the type's tone and two input density stages into damped lines that decay in the reverb time. Early reflection
//! taps on the pre delay line start after the initial delay. Each side sums its early reflections and one tap of
//! every line, then goes through two output density stages. Unless a comment names another source, the numbers and
//! the structure here come from dumps of the MU2000's reverb programs. The defaults are the values the MU2000 loads
//! with each type, read back from it.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/reverbs.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw, XGRoomDecay};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::FirstOrderFilter;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::diffuser::Diffuser;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::tapped_line::{BandLimited, TappedLine, TappedLineOptions};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{
    DIFFUSION_SPREAD, XG_GRID_RATE, eq_frequency, feedback_gain, high_damp_corner, initial_delay, reverb_time,
    room_line, room_reverb_time, room_tap,
};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::levels::{balance_dry, balance_wet};

/// A density stage: its delay in 44.1 kHz samples and its allpass gain.
type Stage = (f64, f64);

/// A family of reverb types: the lines, the density stages and the early reflections they share. The shaped rooms
/// take their lines from the room dimensions instead. The families' numbers come from dumps of the MU2000's reverb
/// programs.
struct ReverbFamily {
    /// The lengths of the six lines of the reverb block in 44.1 kHz samples (0 for none). The variation and
    /// insertion blocks run the first four.
    lines: [f64; 6],
    /// The output tap of each line at Diffusion 0, in 44.1 kHz samples.
    taps: [f64; 6],
    /// The two input density stages.
    input: [Stage; 2],
    /// The two output density stages of the left side.
    left: [Stage; 2],
    /// The two output density stages of the right side.
    right: [Stage; 2],
    /// A second left tap of one line in the reverb block, deeper than the line is long: the line's index in the
    /// family and the tap's delay in 44.1 kHz samples.
    deep_left: Option<(usize, f64)>,
}

/// The early reflections of a type in the reverb block: up to four taps per side after the initial delay, the same
/// tap times on both sides at Diffusion 0 (above it the even taps reach the right side later, the odd taps the left
/// one), each side with its own gains. The first tap has the same gain on both sides in every set. The variation
/// and insertion blocks have a single tap per side, the left one at the initial delay itself and the right one
/// Diffusion's spread later, with twice the first tap's gain (in the dumps of every family).
struct ReverbEarly {
    /// The taps after the initial delay, in 44.1 kHz samples.
    taps: [f64; 4],
    /// Each tap's gain on the left side (0 where it has none).
    left: [f64; 4],
    /// Each tap's gain on the right side (0 where it has none).
    right: [f64; 4],
}

static HALL: ReverbFamily = ReverbFamily {
    lines: [4570.0, 3920.0, 3295.0, 2894.0, 2254.0, 4103.0],
    taps: [3643.0, 2988.0, 2369.0, 1388.0, 919.0, 2167.0],
    input: [(1255.0, 0.658), (976.0, 0.7)],
    left: [(829.0, 0.711), (680.0, 0.709)],
    right: [(842.0, 0.707), (694.0, 0.704)],
    deep_left: None,
};

static ROOM: ReverbFamily = ReverbFamily {
    lines: [2645.0, 2233.0, 1909.0, 1657.0, 1440.0, 2970.0],
    taps: [2337.0, 1939.0, 1644.0, 1053.0, 1175.0, 2607.0],
    input: [(485.0, 0.608), (603.0, 0.56)],
    left: [(212.0, 0.622), (327.0, 0.627)],
    right: [(224.0, 0.604), (321.0, 0.632)],
    deep_left: None,
};

static STAGE: ReverbFamily = ReverbFamily {
    lines: [3608.0, 3392.0, 3221.0, 2884.0, 2430.0, 3934.0],
    taps: [3216.0, 2533.0, 1994.0, 1391.0, 718.0, 3492.0],
    input: [(1466.0, 0.691), (1257.0, 0.712)],
    left: [(825.0, 0.676), (1063.0, 0.621)],
    right: [(847.0, 0.669), (1071.0, 0.619)],
    deep_left: None,
};

/// PLATE has no fifth line. Its left side reads the fourth line a second time instead, 65.6 ms back (the MU2000
/// reads the memory where the fifth line would be, which holds the fourth line's past).
static PLATE: ReverbFamily = ReverbFamily {
    lines: [2080.0, 1656.0, 1206.0, 1080.0, 0.0, 1909.0],
    taps: [1155.0, 919.0, 695.0, 591.0, 0.0, 1103.0],
    input: [(753.0, 0.57), (589.0, 0.581)],
    left: [(253.0, 0.567), (380.0, 0.633)],
    right: [(249.0, 0.632), (385.0, 0.628)],
    deep_left: Some((3, 2895.0)),
};

static HALL_EARLY: ReverbEarly = ReverbEarly {
    taps: [677.0, 1223.0, 1921.0, 2711.0],
    left: [0.15, 0.1335, 0.1275, 0.093],
    right: [0.15, 0.1335, 0.1275, 0.093],
};

static ROOM_EARLY: ReverbEarly = ReverbEarly {
    taps: [661.0, 1223.0, 1466.0, 1921.0],
    left: [0.135, 0.12, 0.0675, 0.117],
    right: [0.135, 0.12, 0.0675, 0.117],
};

/// The third tap, the right side's other reflection, sits at the initial delay itself (before the first tap), so
/// only Diffusion moves it. The dumps and a MU2000 measurement both show it there.
static STAGE_EARLY: ReverbEarly = ReverbEarly {
    taps: [617.0, 749.0, 0.0, 0.0],
    left: [0.096, 0.078, 0.0, 0.0],
    right: [0.096, 0.0, 0.084, 0.0],
};

static PLATE_EARLY: ReverbEarly = ReverbEarly {
    taps: [50.0, 154.0, 160.0, 199.0],
    left: [0.12, 0.147, 0.0, 0.096],
    right: [0.12, 0.147, 0.096, 0.0],
};

static WHITE_ROOM_EARLY: ReverbEarly = ReverbEarly {
    taps: [771.0, 1036.0, 1609.0, 1874.0],
    left: [0.0954, 0.0, 0.1125, 0.0],
    right: [0.0954, 0.105, 0.0, 0.1275],
};

static CANYON_EARLY: ReverbEarly = ReverbEarly {
    taps: [2403.0, 2579.0, 3373.0, 3770.0],
    left: [0.0318, 0.0145, 0.0352, 0.0144],
    right: [0.0318, 0.0312, 0.0129, 0.0394],
};

static BASEMENT_EARLY: ReverbEarly = ReverbEarly {
    taps: [1433.0, 1609.0, 2403.0, 2778.0],
    left: [0.0477, 0.0136, 0.055, 0.0112],
    right: [0.0477, 0.0507, 0.0147, 0.0634],
};

/// The tone of the diffused signal of some types: a first order low shelf (corner in Hz, gain in dB). It is fixed
/// per type, no parameter changes it in the dumps.
type Tone = (f64, f64);

/// +2 dB below 100 Hz (HALL 2, HALL L, ROOM 1, ROOM M).
const LOW_BOOST_100_HZ: Tone = (100.0, 2.0);

/// +2 dB below 200 Hz (ROOM 2, ROOM S).
const LOW_BOOST_200_HZ: Tone = (200.0, 2.0);

/// +12 dB below 250 Hz (CANYON).
const LOW_BOOST_250_HZ: Tone = (250.0, 12.0);

/// -2 dB below 1 kHz (STAGE 2).
const LOW_CUT_1_KHZ: Tone = (1000.0, -2.0);

/// The room of a shaped type (WHITE ROOM, TUNNEL, CANYON, BASEMENT). Both members come from the dumps: the wall
/// from the variation block's line lengths, the decays from the lines' loop gains. The shaped rooms run the ROOM
/// family's density stages and take their lines from the room dimensions.
#[derive(Clone, Copy)]
struct Room {
    /// The dimension of the variation block's fourth line, which gets the Wall Vary: 0 width, 1 height, 2 depth.
    wall: usize,
    /// How each dimension (width, height, depth) decays against the reverb time.
    decays: [XGRoomDecay; 3],
}

/// What a type adds to its family and early reflections.
#[derive(Clone, Copy, Default)]
struct ReverbExtras {
    /// The tone of the diffused signal, none if missing.
    tone: Option<Tone>,
    /// The room of a shaped type.
    room: Option<Room>,
}

/// The lines the reverb block runs, the most of any block.
const REVERB_BLOCK_LINES: usize = 6;

/// The lines the variation and insertion blocks run.
const VARIATION_LINES: usize = 4;

/// The longest shaped room line: depth 104 plus Wall Vary 30.
/// Equivalent to: LONGEST_ROOM_LINE
fn longest_room_line() -> f64 {
    room_line(134)
}

/// The longest initial delay and reverb delay of the reverbs (value 63).
/// Equivalent to: LONGEST_DELAY
fn longest_delay() -> f64 {
    initial_delay(63)
}

/// The gain of the pre delay end into the diffusion in the variation and insertion blocks, where the reverb block
/// takes the average of its two pre delay lines at unity (a constant of the MU2000's variation reverb program). It
/// is close to sqrt(6 / 4), which would keep the sum of four lines as loud as the reverb block's six.
const VARIATION_PRE_DELAY_GAIN: f64 = 1.1875;

/// The gain after the first output stage of each side, also while Density turns that stage off (2 in the reverb
/// block's dumps, 2 - 2^-13 in the variation block's).
const FIRST_OUTPUT_STAGE_GAIN: f64 = 2.0;

/// The input gain of a line that does not decay. A line's input is energy normalized, `sqrt(1 - g^2)` times this
/// for a gain per pass g, so a line that decays slower is not louder (fitted to the MU2000's input gains within 0.5
/// %).
const LINE_INPUT: f64 = 0.2041;

/// One of the damped lines.
struct ReverbLine {
    /// Tap 0 is the loop, 1 the left output tap, 2 the right one (and 3 the deep left one).
    line: TappedLine,
    damping: FirstOrderFilter,
    /// The line's input gain.
    input_gain: f64,
    /// The line's index in the family.
    family_line: usize,
}

/// The base of the reverb types (the file header has the signal flow). One program serves every type, with two
/// layouts:
///
/// - The reverb block: each input in its own pre delay line, up to four early reflection taps per side, the average
///   of both lines' pre delay ends into the diffusion, six lines (PLATE five).
/// - The variation and insertion blocks: the average of both inputs in one pre delay line, a single early
///   reflection tap per side, the pre delay end times `VARIATION_PRE_DELAY_GAIN` into the diffusion, four lines.
///
/// Every line decays to -60 dB in the reverb time, its input is energy normalized, and every pass goes through the
/// High Damp low pass. Diffusion spreads the left and right taps, Density switches the stages on (4 all of them, 3
/// without the first input stage, 2 without both, 1 only the second output stages, 0 none). Dry/Wet is the balance
/// law.
/// Parameters: 1 reverb time, 2 diffusion, 3 initial delay, 4 HPF, 5 LPF, 6-9 width, height, depth, wall vary
/// (shaped rooms), 10 Dry/Wet (variation and insertion), 11 reverb delay, 12 density, 13 Er/Rev balance, 14 High
/// Damp, 15 feedback level.
pub struct XGReverbEffect {
    base: XGEffectBase,
    family: &'static ReverbFamily,
    early: &'static ReverbEarly,
    tone: Option<Tone>,
    room: Option<Room>,
    high_pass_left: FirstOrderFilter,
    high_pass_right: FirstOrderFilter,
    low_pass_left: FirstOrderFilter,
    low_pass_right: FirstOrderFilter,
    tone_filter: FirstOrderFilter,
    /// The pre delay lines. Tap 0 is the pre delay end, which feeds back, the others the early reflections (the
    /// variation's mono line has the left and the right one).
    pre_left: TappedLine,
    /// None in the variation and insertion blocks, where it is `pre_left` in TS.
    pre_right: Option<TappedLine>,
    input_stages: [Diffuser; 2],
    left_stages: [Diffuser; 2],
    right_stages: [Diffuser; 2],
    /// The damped lines.
    lines: Vec<ReverbLine>,
    /// The line with the deep left tap (its tap 3), an index into `lines`, if the type has one.
    deep_line: Option<usize>,
    /// The early reflection taps' gains on the left side, times the Er/Rev balance.
    early_left: [f64; 4],
    /// The early reflection taps' gains on the right side, times the Er/Rev balance.
    early_right: [f64; 4],
    /// The pre delay feedback gain.
    feedback: f64,
    /// The lines' share of the Er/Rev balance.
    reverb_level: f64,
}

impl XGReverbEffect {
    /// `extras` is empty by default in TS.
    fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        family: &'static ReverbFamily,
        early: &'static ReverbEarly,
        extras: ReverbExtras,
    ) -> Self {
        let ReverbExtras { tone, room } = extras;
        let ranges = ranges(&[
            (0, 0, 69),
            (1, 0, 10),
            (2, 0, 63),
            (3, 0, 52),
            (4, 34, 60),
            (5, 0, 37),
            (6, 0, 73),
            (7, 0, 104),
            // The Wall Vary stops at 30 on the MU2000 and in the XG specification
            (8, 0, 30),
            (9, 1, 127),
            (10, 0, 63),
            (11, 0, 4),
            (12, 1, 127),
            (13, 1, 10),
            (14, 1, 127),
        ]);
        let base = XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::Balance);
        let variation = base.variation;
        // The pre delay end and the early reflections after the longest initial delay, spread by Diffusion
        let longest_early = longest_delay() + early.taps.iter().copied().fold(0.0, f64::max) + DIFFUSION_SPREAD[10];
        let longest_pre = (2.0 * longest_delay()).max(longest_early);
        // The pre delay end reads band-limited, as its comb repeats the reverb hundreds of times at full feedback
        // Through the all-pass read its 16 kHz band is then up to 1 dB away from the one at 44.1 kHz
        // The early reflections are each read once, so the all-pass read serves them
        let mut pre = |taps: usize| {
            TappedLine::new(
                sample_rate,
                memory,
                taps,
                longest_pre,
                TappedLineOptions {
                    later: &[],
                    band_limited: BandLimited::Taps(&[0]),
                },
            )
        };
        let (pre_left, pre_right) = if variation { (pre(3), None) } else { (pre(5), Some(pre(5))) };
        let mut stage = |delay: f64| Diffuser::new(sample_rate, memory, delay, false);
        let input_stages = [stage(family.input[0].0), stage(family.input[1].0)];
        let left_stages = [stage(family.left[0].0), stage(family.left[1].0)];
        // Sized for the longer of both, as at Diffusion 0 the right stages take the left lengths
        let right_stages = [
            stage(family.right[0].0.max(family.left[0].0)),
            stage(family.right[1].0.max(family.left[1].0)),
        ];
        // The lines this block runs, by their index in the family (PLATE skips its fifth)
        let count = if variation { VARIATION_LINES } else { REVERB_BLOCK_LINES };
        let deep = if variation { None } else { family.deep_left };
        let lines: Vec<ReverbLine> = (0..count)
            .filter(|&k| room.is_some() || family.lines[k] > 0.0)
            .map(|k| {
                let (taps, longest) = match deep {
                    Some((line, delay)) if line == k => (4, delay),
                    _ if room.is_some() => (3, longest_room_line()),
                    _ => (3, family.lines[k]),
                };
                ReverbLine {
                    line: TappedLine::new(sample_rate, memory, taps, longest, TappedLineOptions::default()),
                    damping: FirstOrderFilter::new(sample_rate),
                    input_gain: 0.0,
                    family_line: k,
                }
            })
            .collect();
        let deep_line = deep.and_then(|(line, _)| lines.iter().position(|l| l.family_line == line));
        let mut effect = Self {
            base,
            family,
            early,
            tone,
            room,
            high_pass_left: FirstOrderFilter::new(sample_rate),
            high_pass_right: FirstOrderFilter::new(sample_rate),
            low_pass_left: FirstOrderFilter::new(sample_rate),
            low_pass_right: FirstOrderFilter::new(sample_rate),
            tone_filter: FirstOrderFilter::new(sample_rate),
            pre_left,
            pre_right,
            input_stages,
            left_stages,
            right_stages,
            lines,
            deep_line,
            early_left: [0.0; 4],
            early_right: [0.0; 4],
            feedback: 0.0,
            reverb_level: 1.0,
        };
        effect.reset();
        effect
    }

    /// The reverb block runs two lines per dimension (0-1 width, 2-3 height, 4-5 depth), with the Wall Vary on the
    /// second of each. The variation block runs one line per dimension (0-2) and a fourth on `room.wall`, which
    /// gets the Wall Vary.
    /// - `line`: A line of a shaped room by its family index.
    ///
    /// Returns its room dimension: 0 width, 1 height, 2 depth.
    fn room_dimension(variation: bool, wall: usize, line: usize) -> usize {
        if !variation {
            return line / 2;
        }
        if line == 3 { wall } else { line }
    }

    /// Runs the damped lines on the diffused signal and returns the sums of their left and right output taps.
    /// (Inline in both TS render methods.)
    #[inline]
    fn run_lines(lines: &mut [ReverbLine], diffused: f64) -> (f64, f64) {
        let mut sum_left = 0.0;
        let mut sum_right = 0.0;
        for l in lines {
            l.line.read();
            let back = l.damping.process(l.line.output[0]);
            l.line.write(l.input_gain * diffused + back);
            sum_left += l.line.output[1];
            sum_right += l.line.output[2];
        }
        (sum_left, sum_right)
    }

    /// The reverb block: stereo pre delays and early reflections, up to six lines.
    fn render_stereo(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let Some(pre_right) = &mut self.pre_right else {
            return;
        };
        let pre_left = &mut self.pre_left;
        let (early_left, early_right) = (self.early_left, self.early_right);
        let feedback = self.feedback;
        let [stage1, stage2] = &mut self.input_stages;
        let [left1, left2] = &mut self.left_stages;
        let [right1, right2] = &mut self.right_stages;
        let level = self.reverb_level;
        for i in 0..sample_count {
            let l = self
                .low_pass_left
                .process(self.high_pass_left.process(input_left[i] as f64));
            let r = self
                .low_pass_right
                .process(self.high_pass_right.process(input_right[i] as f64));
            pre_left.read();
            pre_right.read();
            pre_left.write(l + feedback * pre_left.output[0]);
            pre_right.write(r + feedback * pre_right.output[0]);
            let toned = self
                .tone_filter
                .process(0.5 * (pre_left.output[0] + pre_right.output[0]));
            let diffused = stage2.process(stage1.process(toned));
            let (mut sum_left, sum_right) = Self::run_lines(&mut self.lines, diffused);
            if let Some(deep) = self.deep_line {
                sum_left += self.lines[deep].line.output[3];
            }
            let taps = &pre_left.output;
            let wet_left = early_left[0] * taps[1]
                + early_left[1] * taps[2]
                + early_left[2] * taps[3]
                + early_left[3] * taps[4]
                + level * sum_left;
            let taps = &pre_right.output;
            let wet_right = early_right[0] * taps[1]
                + early_right[1] * taps[2]
                + early_right[2] * taps[3]
                + early_right[3] * taps[4]
                + level * sum_right;
            // The reverb block runs only in the system connection, so there is no dry signal
            output_left[i] = left2.process(FIRST_OUTPUT_STAGE_GAIN * left1.process(wet_left)) as f32;
            output_right[i] = right2.process(FIRST_OUTPUT_STAGE_GAIN * right1.process(wet_right)) as f32;
        }
    }

    /// The variation and insertion blocks: one pre delay line for the average of both inputs, four lines.
    fn render_mono(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let (dry, wet) = (self.base.dry, self.base.wet);
        let pre_left = &mut self.pre_left;
        let feedback = self.feedback;
        let [stage1, stage2] = &mut self.input_stages;
        let [left1, left2] = &mut self.left_stages;
        let [right1, right2] = &mut self.right_stages;
        let level = self.reverb_level;
        let early_left = self.early_left[0];
        let early_right = self.early_right[0];
        for i in 0..sample_count {
            let input = self.low_pass_left.process(
                self.high_pass_left
                    .process(0.5 * (input_left[i] as f64 + input_right[i] as f64)),
            );
            pre_left.read();
            pre_left.write(input + feedback * pre_left.output[0]);
            let toned = self
                .tone_filter
                .process(VARIATION_PRE_DELAY_GAIN * pre_left.output[0]);
            let diffused = stage2.process(stage1.process(toned));
            let (sum_left, sum_right) = Self::run_lines(&mut self.lines, diffused);
            let taps = &pre_left.output;
            let wet_left = left2
                .process(FIRST_OUTPUT_STAGE_GAIN * left1.process(early_left * taps[1] + level * sum_left));
            let wet_right = right2
                .process(FIRST_OUTPUT_STAGE_GAIN * right1.process(early_right * taps[2] + level * sum_right));
            output_left[i] = (input_left[i] as f64 * dry + wet_left * wet) as f32;
            output_right[i] = (input_right[i] as f64 * dry + wet_right * wet) as f32;
        }
    }
}

impl XGEffect for XGReverbEffect {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        if self.base.variation {
            self.render_mono(input_left, input_right, output_left, output_right, sample_count);
        } else {
            self.render_stereo(input_left, input_right, output_left, output_right, sample_count);
        }
    }

    fn clear(&mut self) {
        self.high_pass_left.clear();
        self.high_pass_right.clear();
        self.low_pass_left.clear();
        self.low_pass_right.clear();
        self.tone_filter.clear();
        self.pre_left.clear();
        if let Some(pre_right) = &mut self.pre_right {
            pre_right.clear();
        }
        for s in &mut self.input_stages {
            s.clear();
        }
        for s in &mut self.left_stages {
            s.clear();
        }
        for s in &mut self.right_stages {
            s.clear();
        }
        for l in &mut self.lines {
            l.line.clear();
            l.damping.clear();
        }
    }

    fn update(&mut self) {
        let p = self.base.parameters.map(i32::from);
        let variation = self.base.variation;
        let (family, early) = (self.family, self.early);
        self.high_pass_left.set_high_pass(eq_frequency(p[3]), 1.0);
        self.high_pass_right.set_high_pass(eq_frequency(p[3]), 1.0);
        self.low_pass_left.set_low_pass(eq_frequency(p[4]), 1.0);
        self.low_pass_right.set_low_pass(eq_frequency(p[4]), 1.0);
        if let Some(tone) = self.tone {
            self.tone_filter.set_low_shelf_plateau(tone.0, tone.1);
        } else {
            self.tone_filter.set_off();
        }
        let spread = DIFFUSION_SPREAD[p[1] as usize];
        let initial = initial_delay(p[2]);
        let pre = initial + initial_delay(p[10]);
        self.feedback = feedback_gain(p[14]);
        let early_level = balance_dry(p[12]);
        self.reverb_level = balance_wet(p[12]);
        self.pre_left.set_tap(0, pre);
        if let Some(pre_right) = &mut self.pre_right {
            pre_right.set_tap(0, pre);
            for t in 0..4 {
                // Even taps reach the right side later, odd taps the left one
                let odd = t & 1 == 1;
                self.pre_left
                    .set_tap(t + 1, initial + early.taps[t] + if odd { spread } else { 0.0 });
                pre_right.set_tap(t + 1, initial + early.taps[t] + if odd { 0.0 } else { spread });
                self.early_left[t] = early.left[t] * early_level;
                self.early_right[t] = early.right[t] * early_level;
            }
        } else {
            self.pre_left.set_tap(1, initial);
            self.pre_left.set_tap(2, initial + spread);
            // The single tap has twice the gain of the first tap, which is the same on both sides
            let single = 2.0 * early.left[0] * early_level;
            self.early_left[0] = single;
            self.early_right[0] = single;
        }
        // Density: 4 all stages, 3 without the first input stage, 2 without both input stages,
        // 1 only the second output stages, 0 none
        let density = p[11];
        for i in 0..2 {
            let input = family.input[i];
            let left = family.left[i];
            let right = family.right[i];
            self.input_stages[i].set(input.0, input.1, density >= 4 - i as i32);
            self.left_stages[i].set(left.0, left.1, density >= 2 - i as i32);
            // At Diffusion 0 the right stages take the left lengths
            self.right_stages[i].set(
                if spread == 0.0 { left.0 } else { right.0 },
                right.1,
                density >= 2 - i as i32,
            );
        }
        // The lines
        let damp = high_damp_corner(p[13], self.base.sample_rate);
        for (i, l) in self.lines.iter_mut().enumerate() {
            let k = l.family_line;
            let length;
            let tap;
            let time;
            if let Some(room) = &self.room {
                let dimension = Self::room_dimension(variation, room.wall, k);
                // The reverb block adds the Wall Vary to the second line of every dimension
                // The variation adds it only to its fourth line
                let wall = if variation { k == 3 } else { k & 1 == 1 };
                let size = p[5 + dimension] + if wall { p[8] } else { 0 };
                length = room_line(size);
                tap = room_tap(size);
                time = room_reverb_time(p[0], room.decays[dimension]);
            } else {
                length = family.lines[k];
                tap = family.taps[k];
                time = reverb_time(p[0]);
            }
            // The gain per pass at DC, so the line decays by 60 dB in the reverb time
            let gain = 10f64.powf((-3.0 * (length / XG_GRID_RATE)) / time);
            l.input_gain = LINE_INPUT * 0.0f64.max(1.0 - gain * gain).sqrt();
            // The damping low pass carries the gain per pass as its DC gain
            l.damping.set_low_pass(damp, gain);
            l.line.set_tap(0, length);
            // Diffusion takes the left tap of odd lines and the right tap of even lines earlier
            let odd = k & 1 == 1;
            l.line.set_tap(1, if odd { tap - spread } else { tap });
            l.line.set_tap(2, if odd { tap } else { tap - spread });
            if self.deep_line == Some(i)
                && let Some((_, delay)) = family.deep_left
            {
                l.line.set_tap(3, delay);
            }
        }
    }
}

/// HALL 1 (`01 00`).
pub struct XGHall1;

impl XGHall1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [18, 10, 8, 13, 49, 0, 0, 0, 0, 40, 0, 4, 50, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &HALL, &HALL_EARLY, ReverbExtras::default())
    }
}

/// HALL 2 (`01 01`). A low shelf of +2 dB below 100 Hz on the diffused signal.
pub struct XGHall2;

impl XGHall2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [25, 10, 28, 6, 46, 0, 0, 0, 0, 40, 13, 3, 74, 7, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &HALL, &HALL_EARLY, ReverbExtras { tone: Some(LOW_BOOST_100_HZ), room: None })
    }
}

/// HALL M (`01 06`). The GM2 alias of HALL 1.
pub struct XGHallM;

impl XGHallM {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [18, 10, 8, 13, 49, 0, 0, 0, 0, 40, 0, 4, 50, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &HALL, &HALL_EARLY, ReverbExtras::default())
    }
}

/// HALL L (`01 07`). The GM2 alias of HALL 2, with its own reverb time.
pub struct XGHallL;

impl XGHallL {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [18, 10, 28, 6, 46, 0, 0, 0, 0, 40, 13, 3, 74, 7, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &HALL, &HALL_EARLY, ReverbExtras { tone: Some(LOW_BOOST_100_HZ), room: None })
    }
}

/// ROOM 1 (`02 00`). A low shelf of +2 dB below 100 Hz on the diffused signal.
pub struct XGRoom1;

impl XGRoom1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [5, 10, 16, 4, 49, 0, 0, 0, 0, 40, 5, 3, 64, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &ROOM_EARLY, ReverbExtras { tone: Some(LOW_BOOST_100_HZ), room: None })
    }
}

/// ROOM 2 (`02 01`). A low shelf of +2 dB below 200 Hz on the diffused signal.
pub struct XGRoom2;

impl XGRoom2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [12, 10, 5, 4, 38, 0, 0, 0, 0, 40, 0, 4, 50, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &ROOM_EARLY, ReverbExtras { tone: Some(LOW_BOOST_200_HZ), room: None })
    }
}

/// ROOM 3 (`02 02`).
pub struct XGRoom3;

impl XGRoom3 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [9, 10, 47, 5, 36, 0, 0, 0, 0, 40, 0, 4, 60, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &ROOM_EARLY, ReverbExtras::default())
    }
}

/// ROOM S (`02 05`). The GM2 alias of ROOM 2, with its own reverb time.
pub struct XGRoomS;

impl XGRoomS {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [11, 10, 5, 4, 38, 0, 0, 0, 0, 40, 0, 4, 50, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &ROOM_EARLY, ReverbExtras { tone: Some(LOW_BOOST_200_HZ), room: None })
    }
}

/// ROOM M (`02 06`). The GM2 alias of ROOM 1, with its own reverb time.
pub struct XGRoomM;

impl XGRoomM {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [13, 10, 16, 4, 49, 0, 0, 0, 0, 40, 5, 3, 64, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &ROOM_EARLY, ReverbExtras { tone: Some(LOW_BOOST_100_HZ), room: None })
    }
}

/// ROOM L (`02 07`). The GM2 alias of ROOM 3, with its own reverb time.
pub struct XGRoomL;

impl XGRoomL {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [15, 10, 47, 5, 36, 0, 0, 0, 0, 40, 0, 4, 60, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &ROOM_EARLY, ReverbExtras::default())
    }
}

/// STAGE 1 (`03 00`).
pub struct XGStage1;

impl XGStage1 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [19, 10, 16, 7, 54, 0, 0, 0, 0, 40, 0, 3, 64, 6, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &STAGE, &STAGE_EARLY, ReverbExtras::default())
    }
}

/// STAGE 2 (`03 01`). A low shelf of -2 dB below 1 kHz on the diffused signal.
pub struct XGStage2;

impl XGStage2 {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [11, 10, 16, 7, 51, 0, 0, 0, 0, 40, 2, 2, 64, 6, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &STAGE, &STAGE_EARLY, ReverbExtras { tone: Some(LOW_CUT_1_KHZ), room: None })
    }
}

/// PLATE (`04 00`).
pub struct XGPlate;

impl XGPlate {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [25, 10, 6, 8, 49, 0, 0, 0, 0, 40, 2, 3, 64, 5, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &PLATE, &PLATE_EARLY, ReverbExtras::default())
    }
}

/// GM PLATE (`04 07`). The GM2 alias of PLATE, with its own reverb time.
pub struct XGGMPlate;

impl XGGMPlate {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [13, 10, 6, 8, 49, 0, 0, 0, 0, 40, 2, 3, 64, 5, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &PLATE, &PLATE_EARLY, ReverbExtras::default())
    }
}

/// WHITE ROOM (`10 00`). A shaped room: the depth decays longer, the Wall Vary goes on the height in the variation
/// block.
pub struct XGWhiteRoom;

impl XGWhiteRoom {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [9, 5, 11, 0, 46, 30, 50, 70, 7, 40, 34, 4, 64, 7, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &WHITE_ROOM_EARLY, ReverbExtras { tone: None, room: Some(Room { wall: 1, decays: [XGRoomDecay::Even, XGRoomDecay::Even, XGRoomDecay::Longer] }) })
    }
}

/// TUNNEL (`11 00`). A shaped room: the Wall Vary goes on the depth in the variation block. Its early reflections
/// are WHITE ROOM's (the same in the dumps).
pub struct XGTunnel;

impl XGTunnel {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [48, 6, 19, 0, 44, 33, 52, 70, 16, 40, 20, 4, 64, 7, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &WHITE_ROOM_EARLY, ReverbExtras { tone: None, room: Some(Room { wall: 2, decays: [XGRoomDecay::Even, XGRoomDecay::Even, XGRoomDecay::Even] }) })
    }
}

/// CANYON (`12 00`). A shaped room the MU2000 has and the S-YXG50 does not: late, weak reflections, a low shelf of
/// +12 dB below 250 Hz on the diffused signal, the width decays longer, the Wall Vary goes on the width in the
/// variation block.
pub struct XGCanyon;

impl XGCanyon {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [59, 6, 63, 0, 45, 34, 62, 91, 13, 40, 25, 4, 64, 4, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &CANYON_EARLY, ReverbExtras { tone: Some(LOW_BOOST_250_HZ), room: Some(Room { wall: 0, decays: [XGRoomDecay::Longer, XGRoomDecay::Even, XGRoomDecay::Even] }) })
    }
}

/// BASEMENT (`13 00`). A shaped room: the width decays shorter, the depth longer, the Wall Vary goes on the height
/// in the variation block.
pub struct XGBasement;

impl XGBasement {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGReverbEffect {
        const DEFAULTS: Parameters = [3, 6, 3, 0, 34, 26, 29, 59, 15, 40, 32, 4, 64, 8, 64, 0];
        XGReverbEffect::new(sample_rate, memory, block, DEFAULTS, &ROOM, &BASEMENT_EARLY, ReverbExtras { tone: None, room: Some(Room { wall: 1, decays: [XGRoomDecay::Shorter, XGRoomDecay::Even, XGRoomDecay::Longer] }) })
    }
}
