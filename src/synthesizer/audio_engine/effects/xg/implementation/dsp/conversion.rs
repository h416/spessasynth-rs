//! The XG parameter laws: what the value of a parameter means in physical units (Hz, dB, seconds, gains, delays in
//! whole 44.1 kHz samples like the MU2000's), one section per family. Sources: the tables of the XG specification,
//! the MU2000's effect programs and measurements (the S-YXG50 where they agree).
//!
//! The MU2000 is the Yamaha XG sound module the types are modeled on. The S-YXG50 is Yamaha's XG software
//! synthesizer, with simpler versions of most types. The dumps are the effect programs and their coefficients
//! read out of the MU2000's effect DSP for each type and parameter value.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/conversion.ts

use super::enums::XGRoomDecay;
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::prototype_corner;
use crate::synthesizer::audio_engine::effects::dsp::js_round;

/// The rate the XG delay programs count in: the MU2000 (and the S-YXG50) runs at 44.1 kHz, and its delays read
/// whole samples of it.
pub const XG_GRID_RATE: f64 = 44_100.0;

/// The MU2000's count of 44.1 kHz samples per 0.1 ms, in 4096ths of a sample: 4.40991 instead of 4.41, 0.002 %
/// short. From the dumps, and its DELAY L,C,R measures the same (500 ms is 22049 samples, not 22050).
const TENTH_MS_COUNT: f64 = 18_063.0;

// EQ: the frequency table and the gains and widths of the bands and shelves
// From the tables of the XG specification

/// The EQ frequency table (table #3 of the XG specification), in Hz. The EQ, shelf and filter frequency parameters
/// index it, 0-60.
#[rustfmt::skip]
const EQ_FREQUENCIES: [u16; 61] = [
    20, 22, 25, 28, 32, 36, 40, 45, 50, 56, 63, 70, 80, 90, 100, 110, 125, 140, 160, 180, 200, 225, 250, 280, 315,
    355, 400, 450, 500, 560, 630, 700, 800, 900, 1000, 1100, 1200, 1400, 1600, 1800, 2000, 2200, 2500, 2800, 3200,
    3600, 4000, 4500, 5000, 5600, 6300, 7000, 8000, 9000, 10_000, 11_000, 12_000, 14_000, 16_000, 18_000, 20_000,
];

/// - `index`: An EQ frequency parameter.
///
/// Returns the frequency in Hz.
pub fn eq_frequency(index: i32) -> f64 {
    EQ_FREQUENCIES[index.clamp(0, EQ_FREQUENCIES.len() as i32 - 1) as usize] as f64
}

/// - `value`: An EQ gain parameter (52-76, 64 is 0 dB).
///
/// Returns the gain in dB, 1 dB per step.
pub fn eq_gain(value: i32) -> f64 {
    (value - 64).clamp(-12, 12) as f64
}

/// - `width`: An EQ width parameter (10-120).
///
/// Returns the Q of the band, a tenth of the value.
pub fn eq_q(width: i32) -> f64 {
    width as f64 / 10.0
}

// Delays: delay times, feedback, High Damp and the tap levels
// Measured on the MU2000, where these laws are the S-YXG50's (the taps and the feedback exact, High Damp within
// 0.02 dB per pass)

/// Counts `TENTH_MS_COUNT` / 4096 samples per 0.1 ms and rounds down like the MU2000, so the taps sit where the
/// MU2000's do.
/// - `value`: A delay time parameter, in steps of 0.1 ms.
///
/// Returns the delay in whole 44.1 kHz samples.
pub fn delay_samples(value: f64) -> f64 {
    ((value * TENTH_MS_COUNT) / 4096.0).floor()
}

/// The feedback law of the delays, flangers, phasers and reverb pre delays: 64 is none, 127 is +0.961 (-0.35 dB per
/// pass), 1 is -0.961 (inverted).
/// - `value`: A feedback level parameter (1-127).
///
/// Returns the feedback gain.
pub fn feedback_gain(value: i32) -> f64 {
    ((value - 64) * 125) as f64 / 8192.0
}

/// The High Damp of the delay feedback (1-10, the specification's 0.1-1.0): the feedback tap is averaged with the
/// same tap one 44.1 kHz sample later, this weight on the tap and the rest on the later read. 10 leaves the tap
/// alone, 1 is a plain average (a low pass at 11.025 kHz).
/// - `value`: The High Damp parameter (1-10).
///
/// Returns the weight of the tap.
pub fn high_damp_weight(value: i32) -> f64 {
    (value + 8) as f64 / 18.0
}

/// The level law of the extra delay taps (the center tap of DELAY L,C,R, the second taps of ECHO) and the drives'
/// output level (from the dumps of the drive programs): the square of the value over 127.
/// - `value`: A level parameter (0-127).
///
/// Returns the gain.
pub fn level_gain(value: i32) -> f64 {
    let x = value as f64 / 127.0;
    x * x
}

// LFO and modulation: rates, the delay offset, sweeps, feedback and phase differences
// Measured on the MU2000 unless a comment names another source

/// The LFO frequency table of the MU128 (an earlier XG module) and the MU2000. It is finer than table #1 of the XG
/// specification, where each pair of neighboring values below 64 shares one rate: linear from 0 at value 0 with the
/// slope doubling at the breakpoints, in units of `LFO_UNIT`. Value 1 is 0.042 Hz, 64 is 2.69 Hz, 127 is 39.7 Hz.
/// It is the S-YXG50's table, which 33 values measured on the MU2000 match.
const LFO_POINTS: [(f64, f64); 8] = [
    (0.0, 0.0),
    (64.0, 64.0),
    (76.0, 88.0),
    (88.0, 136.0),
    (101.0, 240.0),
    (113.0, 432.0),
    (125.0, 816.0),
    (127.0, 944.0),
];

/// The unit of `LFO_POINTS` in Hz: 22050 / 2^19 (0.042 Hz), the S-YXG50's LFO step (its LFO frequency is a
/// coefficient times 22050 Hz).
const LFO_UNIT: f64 = 22_050.0 / (1u32 << 19) as f64;

/// - `value`: An LFO frequency parameter (0-127).
///
/// Returns the frequency in Hz.
pub fn lfo_frequency(value: i32) -> f64 {
    let v = value.clamp(0, 127) as f64;
    for i in 1..LFO_POINTS.len() {
        let (high, top) = LFO_POINTS[i];
        if v <= high {
            let (low, bottom) = LFO_POINTS[i - 1];
            return (bottom + ((top - bottom) * (v - low)) / (high - low)) * LFO_UNIT;
        }
    }
    LFO_POINTS[LFO_POINTS.len() - 1].1 * LFO_UNIT
}

/// Where the MU2000 starts an LFO when a type loads (the `Lfo` ramp's phase): a quarter cycle, so a triangle starts
/// at its center, rising, and the sweeps start in their middle.
pub const LFO_START: f64 = 0.5;

/// Table #2 of the XG specification, the modulation delay offset in 0.1 ms: the value itself up to 10 ms (value
/// 100), then these coarser steps up to 50 ms (values 101-127).
#[rustfmt::skip]
const COARSE_OFFSET: [i32; 27] = [
    111, 122, 133, 144, 155, 171, 186, 202, 218, 233, 249, 265, 280, 296, 312, 328, 343, 359, 375, 390, 406, 422,
    437, 453, 469, 484, 500,
];

/// - `value`: A delay offset parameter (0-127).
///
/// Returns the offset in whole 44.1 kHz samples.
pub fn offset_samples(value: i32) -> f64 {
    let v = value.clamp(0, 127);
    delay_samples((if v <= 100 { v } else { COARSE_OFFSET[(v - 101) as usize] }) as f64)
}

/// The longest delay offset in 44.1 kHz samples (50 ms).
/// Equivalent to: LONGEST_OFFSET
pub fn longest_offset() -> f64 {
    offset_samples(127)
}

/// The sweep of the choruses and celestes: 1024 samples at 127 in whole steps (0.18 ms per value), finer than the
/// S-YXG50's 4-sample steps (`4 trunc(256 v / 127)`, the same at 64 and 127, up to 3 samples short between).
/// - `value`: The LFO depth parameter.
///
/// Returns the sweep in 44.1 kHz samples.
pub fn chorus_sweep(value: i32) -> f64 {
    ((1024 * value) as f64 / 127.0).floor()
}

/// The sweep of the flangers: half the chorus sweep, 512 samples (11.6 ms) at 127.
/// - `value`: The LFO depth parameter.
///
/// Returns the sweep in 44.1 kHz samples.
pub fn flanger_sweep(value: i32) -> f64 {
    ((512 * value) as f64 / 127.0).floor()
}

/// The feedback law of the choruses and celestes: 64 is none, 127 is +0.723, 1 is -0.723 (inverted).
/// - `value`: The feedback level parameter (1-127).
///
/// Returns the feedback gain.
pub fn chorus_feedback(value: i32) -> f64 {
    ((value - 64) * 94) as f64 / 8192.0
}

/// The pitch modulation sweep of the rotary speaker, tremolo and auto pan: 4 samples per 4 steps, 124 samples (2.8
/// ms) at 127.
/// - `value`: The depth parameter.
///
/// Returns the sweep in 44.1 kHz samples.
pub fn pitch_sweep(value: i32) -> f64 {
    (4 * (value >> 2)) as f64
}

/// The symphonic's slow sweep: 5/8 of the depth in whole steps, each 512/127 samples (318 samples at 127). The
/// S-YXG50's value is about twice that and its sweep covers only the middle half of it.
/// - `value`: The LFO depth parameter.
///
/// Returns the sweep in 44.1 kHz samples.
pub fn symphonic_slow_sweep(value: i32) -> f64 {
    ((((5 * value) >> 3) * 512) as f64 / 127.0).floor()
}

/// The symphonic's fast sweep: 3/8 of the depth in whole steps, each 512/127 samples (189 samples at 127).
/// - `value`: The LFO depth parameter.
///
/// Returns the sweep in 44.1 kHz samples.
pub fn symphonic_fast_sweep(value: i32) -> f64 {
    ((((3 * value) >> 3) * 512) as f64 / 127.0).floor()
}

/// The phase difference law (the flangers' and tremolo's LFO phase): the right side leads the left by 3 degrees per
/// step above 64, so 4 and 124 are half a cycle (the XG specification's -180 to +180 degrees over 4-124).
/// - `value`: The phase difference parameter (4-124).
///
/// Returns the right side's lead in LFO phase units (2 per cycle, the `Lfo` ramp's).
pub fn phase_lead(value: i32) -> f64 {
    ((value - 64) * 3) as f64 / 180.0
}

/// The gain of a tap against its line (+2.96 dB) in the chorus law, the rotary speaker and the tremolo (MU2000
/// measurement). The other modulation programs have their own.
pub const MODULATION_TAP_LEVEL: f64 = 45.0 / 32.0;

/// How far the MU2000 keeps the phasers' `1 - a` above the fourth power law at the bottom of the sweep (measured
/// 4e-5 to 7e-5 from position 0 to 56). It sets the lowest 90 degree point to 0.4 Hz and moves the notches of the
/// positions under 32, all under 50 Hz.
const SWEEP_FLOOR: f64 = 1.0 / (1u32 << 14) as f64;

/// The phasers' sweep law: `1 - a` of the MU2000's 44.1 kHz all-pass at a sweep position, the fourth power of the
/// position over 127, lifted by `SWEEP_FLOOR` at the bottom. 127 is a plain sample of delay (11.0 kHz at 90
/// degrees), 64 puts 90 degrees at 468 Hz, 16 at 2.2 Hz.
/// - `position`: The sweep position (0-127, the scale of the phaser's offset parameter, fractions between the
///   values).
///
/// Returns `1 - a` at 44.1 kHz.
#[inline]
pub fn phaser_sweep(position: f64) -> f64 {
    // Squared twice rather than a power, as the phasers call it every sample
    let r = position / 127.0;
    let x = r * r;
    SWEEP_FLOOR + (1.0 - SWEEP_FLOOR) * x * x
}

/// The MU2000's auto wah cutoff table: the Chamberlin F at 44.1 kHz per cutoff value, in 1/32768. Measured on the
/// MU2000 (each value's band pass fitted, the fits fall on this grid). Value 0 is 52 Hz, 64 is 1.1 kHz, 127 is F =
/// 1 (7.35 kHz nominal, the warped poles peak near 7.5 kHz with a high resonance). It is the S-YXG50's table (`2^v
/// / 256` on a grid of 1/64 octave) in finer steps plus 1/256, which puts every value about 27 Hz above the
/// S-YXG50's.
#[rustfmt::skip]
const WAH_CUTOFFS: [u16; 128] = [
    244, 256, 269, 282, 297, 312, 329, 346, 365, 385, 406, 429, 453, 478, 504, 533, 562, 593, 626, 661, 698, 736,
    776, 818, 862, 908, 957, 1007, 1060, 1115, 1173, 1233, 1296, 1361, 1429, 1500, 1573, 1650, 1729, 1811, 1897,
    1986, 2079, 2174, 2273, 2376, 2482, 2592, 2706, 2824, 2945, 3071, 3201, 3336, 3474, 3617, 3765, 3917, 4074,
    4235, 4402, 4574, 4751, 4933, 5121, 5312, 5511, 5715, 5925, 6141, 6361, 6589, 6823, 7063, 7310, 7561, 7821,
    8088, 8361, 8642, 8929, 9222, 9524, 9833, 10_150, 10_475, 10_806, 11_146, 11_494, 11_851, 12_217, 12_588,
    12_970, 13_360, 13_761, 14_169, 14_587, 15_011, 15_447, 15_893, 16_349, 16_814, 17_287, 17_772, 18_267, 18_773,
    19_290, 19_814, 20_352, 20_900, 21_460, 22_031, 22_613, 23_204, 23_810, 24_426, 25_057, 25_698, 26_348, 27_014,
    27_693, 28_385, 29_089, 29_803, 30_534, 31_278, 32_036, 32_767,
];

/// - `value`: An auto wah cutoff position (0-127, fractions between the table's values).
///
/// Returns the Chamberlin F at 44.1 kHz.
#[inline]
pub fn wah_cutoff(value: f64) -> f64 {
    let v = 0.0f64.max(127.0f64.min(value));
    let i = 126.0f64.min(v.floor());
    let a = WAH_CUTOFFS[i as usize] as f64;
    let b = WAH_CUTOFFS[i as usize + 1] as f64;
    (a + (b - a) * (v - i)) / 32_768.0
}

// Space: the reverbs, early reflections, gate reverbs and karaoke
// Unless a comment names another source, the numbers here come from dumps of the MU2000's effect programs

/// - `value`: An initial or reverb delay parameter (0-127, table #5 of the XG specification, continued past 63 like
///   the MU2000's early reflections).
///
/// Returns the delay in whole 44.1 kHz samples: 0.1 ms to 200 ms in equal steps, rounded to 0.1 ms.
pub fn initial_delay(value: i32) -> f64 {
    delay_samples(js_round(1.0 + (value * 1999) as f64 / 127.0))
}

/// - `value`: A karaoke delay parameter (0-127, table #7).
///
/// Returns the delay in whole 44.1 kHz samples: 0.1 ms to 400 ms in equal steps, rounded to 0.1 ms.
pub fn karaoke_delay(value: i32) -> f64 {
    delay_samples(js_round(1.0 + (value * 3999) as f64 / 127.0))
}

/// The corners of the High Damp low pass (1-10, the specification's 0.1-1.0) at 44.1 kHz, in Hz. The reverbs damp
/// every pass of their lines with it, the early reflections their feedback. 8 is the S-YXG50's fixed reverb damping
/// (11 kHz, the average of two samples), 10 is nearly flat.
#[rustfmt::skip]
const HIGH_DAMP_FREQUENCIES: [u16; 10] = [
    4000, 5000, 6300, 7000, 8000, 9000, 10_000, 11_000, 16_000, 20_000,
];

/// The MU2000 designs its damping low passes by the bilinear transform at 44.1 kHz, which compresses the high
/// corners toward its Nyquist: its 20 kHz one takes 0.4 dB off 16 kHz per pass, a 20 kHz low pass prewarped at 48
/// kHz takes 0.85 dB, at 96 kHz 2 dB, and a loop adds that up on every pass. So at any rate the damping keeps the
/// analog prototype of the MU2000's 44.1 kHz filter instead of prewarping its corner there (`prototype_corner`,
/// like `FirstOrderFilter::set_damp` for the Roland Sound Canvas, the GS reference): within 0.1 dB per pass of the
/// MU2000 up to 16 kHz at 48 kHz.
/// - `value`: A High Damp parameter (1-10).
/// - `sample_rate`: The host rate.
///
/// Returns the corner to design its first order low pass with at the host rate.
pub fn high_damp_corner(value: i32, sample_rate: f64) -> f64 {
    prototype_corner(
        HIGH_DAMP_FREQUENCIES[(value.clamp(1, 10) - 1) as usize] as f64,
        sample_rate,
        XG_GRID_RATE,
    )
}

/// The reverb time of every Reverb Time value (0-69) in seconds, at DC: the time a reverb line takes to decay by 60
/// dB. The MU2000 normalizes each line to it, whatever its length. Each value is the mean of the reverb times that
/// the line gains of HALL, ROOM, STAGE and PLATE in the dumps give. Up to 47 it is the specification's table #4
/// minus about 0.3 s, above it compresses (69 is 19 s, not 30 s). The same as the S-YXG50 over the whole range.
#[rustfmt::skip]
const REVERB_TIMES: [f64; 70] = [
    0.099, 0.103, 0.205, 0.307, 0.407, 0.498, 0.61, 0.689, 0.81, 0.915, 0.992, 1.12, 1.214, 1.317, 1.427, 1.486,
    1.612, 1.678, 1.82, 1.895, 1.973, 2.14, 2.228, 2.32, 2.416, 2.515, 2.619, 2.728, 2.84, 2.957, 2.957, 3.08,
    3.207, 3.339, 3.477, 3.477, 3.621, 3.771, 3.771, 3.926, 4.088, 4.088, 4.257, 4.257, 4.432, 4.432, 4.616, 4.807,
    4.807, 5.004, 5.004, 5.426, 6.126, 6.642, 6.917, 7.499, 8.13, 8.463, 9.181, 9.557, 9.951, 11.236, 12.182,
    13.204, 14.315, 14.911, 16.163, 16.826, 18.247, 18.996,
];

/// The decay curve's step: the reverb time grows by e every this many steps of the MU2000's damping index (the
/// 8-bit index into its table of loop gains, which the Reverb Time picks for each line). The shaped rooms move the
/// decay of some dimensions by whole steps, and the reflection gains follow the same curve. Fitted to the shaped
/// rooms' loop gains and the reflection gains of the dumps.
const DECAY_STEP: f64 = 24.707;

/// The reverb time of the shaped rooms against the others (their lines are normalized a little shorter), fitted to
/// their loop gains.
const ROOM_TIME_SCALE: f64 = 0.973;

/// The steps a longer decaying room dimension adds to its decay per Reverb Time value (WHITE ROOM and BASEMENT
/// depth, CANYON width), taken from the loop gains in whole steps of `DECAY_STEP`. Larger where the time table
/// makes large steps, 0 at the top where the table ends.
#[rustfmt::skip]
const LONGER_DECAY_STEPS: [i32; 70] = [
    1, 17, 10, 7, 5, 8, 7, 7, 5, 5, 7, 6, 5, 5, 4, 6, 5, 6, 5, 5, 6, 5, 5, 5, 5, 5, 5, 5, 5, 4, 6, 5, 5, 5, 4, 5, 5,
    4, 5, 5, 4, 4, 3, 3, 2, 3, 2, 1, 1, 2, 7, 6, 5, 5, 5, 5, 3, 3, 2, 4, 7, 6, 5, 5, 4, 3, 3, 2, 1, 0,
];

/// The steps a shorter decaying room dimension takes off (BASEMENT width).
#[rustfmt::skip]
const SHORTER_DECAY_STEPS: [i32; 70] = [
    0, -1, -17, -10, -7, -12, -10, -8, -7, -7, -9, -8, -7, -7, -6, -7, -7, -6, -6, -6, -7, -7, -7, -6, -6, -7, -7,
    -6, -6, -6, -6, -6, -6, -6, -6, -6, -6, -6, -6, -6, -7, -6, -6, -5, -6, -6, -6, -6, -4, -3, -1, -3, -5, -7, -6,
    -8, -7, -6, -5, -4, -4, -5, -6, -7, -6, -7, -7, -6, -2, -1,
];

/// - `value`: A Reverb Time parameter (0-69).
///
/// Returns the reverb time of a line in seconds.
pub fn reverb_time(value: i32) -> f64 {
    REVERB_TIMES[value.clamp(0, 69) as usize]
}

/// - `value`: A Reverb Time parameter (0-69).
/// - `decay`: How the line's room dimension decays.
///
/// Returns the reverb time of a line of a shaped room (WHITE ROOM, TUNNEL, CANYON, BASEMENT) in seconds.
pub fn room_reverb_time(value: i32, decay: XGRoomDecay) -> f64 {
    let v = value.clamp(0, 69) as usize;
    let steps = match decay {
        XGRoomDecay::Longer => LONGER_DECAY_STEPS[v],
        XGRoomDecay::Shorter => SHORTER_DECAY_STEPS[v],
        XGRoomDecay::Even => 0,
    };
    REVERB_TIMES[v] * ROOM_TIME_SCALE * (steps as f64 / DECAY_STEP).exp()
}

/// The spread of the left and right taps per Diffusion value (0-10), in 44.1 kHz samples: one side of each reverb
/// line tap (and of the reverb's early reflection taps) moves by it, 0 leaves the reverb mono.
pub const DIFFUSION_SPREAD: [f64; 11] = [0.0, 2.0, 4.0, 7.0, 10.0, 15.0, 20.0, 30.0, 40.0, 80.0, 127.0];

/// The delay between the two reflection groups of the early reflections per Diffusion value (0-10), in 44.1 kHz
/// samples: one sample longer than the reverbs' spread at every value.
/// Equivalent to: CROSS_DELAYS
pub fn cross_delay(diffusion: usize) -> f64 {
    DIFFUSION_SPREAD[diffusion] + 1.0
}

/// The room dimensions (table #11, 0.5 m to 30.2 m at index 104, continued to 42.6 m for the Wall Vary) as the one
/// way travel time at 344 m/s, in steps of 10 us. Index 0-134, the dimension plus the Wall Vary. Indexes 26, 60,
/// 100 and 122 sit a step or two above the plain conversion, so the lines and taps come out as the MU2000's for
/// every index (each checked against the dumps).
#[rustfmt::skip]
const ROOM_SIZES: [u16; 135] = [
    145, 232, 290, 377, 436, 523, 581, 668, 755, 813, 901, 959, 1046, 1133, 1191, 1279, 1337, 1424, 1511, 1569,
    1656, 1715, 1802, 1889, 1947, 2034, 2094, 2180, 2267, 2325, 2412, 2500, 2558, 2645, 2732, 2790, 2877, 2965,
    3023, 3110, 3197, 3255, 3343, 3430, 3517, 3575, 3662, 3750, 3808, 3895, 3982, 4069, 4127, 4215, 4302, 4389,
    4476, 4534, 4622, 4709, 4797, 4883, 4970, 5029, 5116, 5203, 5290, 5377, 5465, 5552, 5639, 5726, 5813, 5872,
    5959, 6046, 6133, 6220, 6308, 6395, 6511, 6598, 6686, 6773, 6860, 6947, 7034, 7122, 7238, 7325, 7412, 7500,
    7587, 7703, 7790, 7877, 7994, 8081, 8168, 8284, 8374, 8488, 8575, 8691, 8779, 8895, 9011, 9098, 9215, 9331,
    9418, 9534, 9651, 9767, 9883, 9970, 10_087, 10_203, 10_319, 10_436, 10_581, 10_697, 10_814, 10_930, 11_046,
    11_191, 11_308, 11_453, 11_569, 11_715, 11_831, 11_976, 12_093, 12_238, 12_383,
];

/// - `index`: A room dimension (0-134, the dimension plus the Wall Vary).
///
/// Returns the length of the reverb line of that dimension in whole 44.1 kHz samples (the MU2000 counts
/// `TENTH_MS_COUNT` / 40960 of them per 10 us, like its 0.1 ms delays).
pub fn room_line(index: i32) -> f64 {
    let i = index.clamp(0, ROOM_SIZES.len() as i32 - 1) as usize;
    ((ROOM_SIZES[i] as f64 * TENTH_MS_COUNT) / 40_960.0).floor()
}

/// - `index`: A room dimension (0-134).
///
/// Returns the output tap of its line, half way along it (halved in 10 us steps first, like the MU2000).
pub fn room_tap(index: i32) -> f64 {
    let i = index.clamp(0, ROOM_SIZES.len() as i32 - 1) as usize;
    (((ROOM_SIZES[i] / 2) as f64 * TENTH_MS_COUNT) / 40_960.0).floor()
}

/// The room size scale of the early reflection patterns (table #6, 0.1-7.0) in tenths. Index 0-44.
#[rustfmt::skip]
const ROOM_SCALES: [i32; 45] = [
    1, 3, 4, 6, 7, 9, 10, 12, 14, 15, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 32, 34, 35, 37, 39, 40, 42, 43, 45,
    46, 48, 50, 51, 53, 54, 56, 57, 59, 61, 62, 64, 65, 67, 68, 70,
];

/// - `samples`: A reflection's delay at room size 1.0, in 44.1 kHz samples.
/// - `size`: The Room Size parameter (0-44).
///
/// Returns its delay at that room size, in whole 44.1 kHz samples.
pub fn room_scaled(samples: i32, size: i32) -> f64 {
    let scale = ROOM_SCALES[size.clamp(0, 44) as usize];
    ((samples * scale) as f64 / 10.0).trunc()
}

/// The level index shift of every reflection per Liveness value (0-10): dead rooms lose the weak reflections, live
/// ones bring them all close to the strongest.
pub const LIVENESS_SHIFTS: [i32; 11] = [-40, -30, -20, -12, -6, 0, 10, 20, 32, 45, 60];

/// How far under the top a reflection of level index 0 sits, in powers of ten of the gain (63.2 dB). It belongs to
/// the fitted curve of `reflection_gain`.
const REFLECTION_DROP: f64 = 3.1622;

/// The gain of a reflection (and the karaoke and gate taps), on the same curve as the reverb decay: -6 dB at the
/// top, 1 dB weaker per few steps near it and much weaker far below. The S-YXG50's gain table as a curve, fitted to
/// the MU2000's reflection gains (within 0.006 dB over all 11 Liveness values).
/// - `index`: The level index (the pattern's level plus the liveness shift).
///
/// Returns the gain, at most 0.5.
pub fn reflection_gain(index: i32) -> f64 {
    0.5 * 10f64.powf(-REFLECTION_DROP * (-index as f64 / DECAY_STEP).exp())
}

// Drive: the drive gain and the clip stack's edge
// From the dumps of the MU2000's drive programs

/// The drive law's floor: the MU2000's drive coefficient runs linearly from this fraction of its top at drive 0 to
/// the top at drive 127, and the gain into the stack is its square.
const DRIVE_FLOOR: f64 = 704.0 / 32_767.0;

/// Below this drive the output level makes up for the smaller drive gain, so drives 0-10 have the same small-signal
/// gain.
const COMPENSATED_DRIVE: i32 = 10;

/// - `value`: A drive parameter (0-127).
///
/// Returns the gain into the clip stack relative to drive 127.
pub fn drive_gain(value: i32) -> f64 {
    let coefficient = DRIVE_FLOOR + ((1.0 - DRIVE_FLOOR) * value as f64) / 127.0;
    coefficient * coefficient
}

/// - `value`: A drive parameter (0-127).
///
/// Returns what the output level makes up for under drive 10 (the smaller drive gain), 1 from there on.
pub fn drive_compensation(value: i32) -> f64 {
    drive_gain(value.max(COMPENSATED_DRIVE)) / drive_gain(value)
}

/// The edge law of the drives' clip stack: the factor between the input gains of its five clippers. Edge 127 (1)
/// clips all five at once, a plain hard clipper. Edge 0 (1.99) spreads their thresholds over 24 dB, a soft knee.
/// - `value`: An edge parameter (0-127).
///
/// Returns the factor, 1 to 1.99.
pub fn edge_factor(value: i32) -> f64 {
    (255 - value) as f64 / 128.0
}
