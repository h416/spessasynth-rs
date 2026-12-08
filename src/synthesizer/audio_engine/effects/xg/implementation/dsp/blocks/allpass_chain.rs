//! The phaser's chain of all-passes and the one sample lag.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/blocks/allpass_chain.ts

use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::{FLUSH, allpass_coefficient};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::XG_GRID_RATE;

/// One sample of delay at 44.1 kHz: a plain delay there, at other rates the first order all-pass with the same
/// delay at low frequencies (see `AllpassChain`).
pub struct SampleLag {
    a: f64,
    state: f64,
}

impl SampleLag {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            a: allpass_coefficient(1.0, XG_GRID_RATE / sample_rate),
            state: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let y = self.state - self.a * x;
        let state = x + self.a * y;
        // A decaying state gets stuck among the subnormals, which are slow
        self.state = if state.abs() < FLUSH { 0.0 } else { state };
        y
    }

    pub fn clear(&mut self) {
        self.state = 0.0;
    }
}

/// The phaser's chain: first order all-passes `(z^-1 - a) / (1 - a z^-1)` that share one coefficient, between fixed
/// lags of one 44.1 kHz sample, with a feedback from the chain's output into its input.
///
/// The MU2000 runs the chain at 44.1 kHz, where a lag is a plain sample of delay (an all-pass with `a = 0`). At
/// other rates every section keeps its delay at low frequencies: its `(1 - a) / (1 + a)` scales with 44.1 kHz over
/// the host rate, a lag included. The notches and resonances below a few kHz stay where the MU2000 puts them, and
/// the top of the sweep moves up a little at higher rates. A lag that is not a whole host sample makes the feedback
/// loop delay-free, so the loop is solved per sample (every section is linear in its input).
///
/// Per sample: `set_coefficient` when the sweep moved, then `process`. The output of every section stays readable
/// in `taps`, the lags in front first. The swept sections share one coefficient, so a sweep step is one number.
pub struct AllpassChain {
    /// The output of each section this sample, in chain order.
    pub taps: Vec<f64>,
    /// The swept sections, and the most there can be.
    stages: usize,
    max_stages: usize,
    lags_before: usize,
    lags_after: usize,
    /// 44.1 kHz over the host rate.
    scale: f64,
    /// The coefficient of the lags at this rate (0 at 44.1 kHz).
    lag: f64,
    /// The coefficient of the swept sections.
    swept: f64,
    /// The state of each section, `x[n-1] + a y[n-1]`.
    states: Vec<f64>,
    feedback: f64,
}

impl AllpassChain {
    /// - `max_stages`: The most swept sections.
    /// - `lags_before`: The 44.1 kHz sample lags in front of the swept sections.
    /// - `lags_after`: The lags behind them.
    pub fn new(sample_rate: f64, max_stages: usize, lags_before: usize, lags_after: usize) -> Self {
        let scale = XG_GRID_RATE / sample_rate;
        let length = max_stages + lags_before + lags_after;
        Self {
            taps: vec![0.0; length],
            stages: 0,
            max_stages,
            lags_before,
            lags_after,
            scale,
            lag: allpass_coefficient(1.0, scale),
            swept: 0.0,
            states: vec![0.0; length],
            feedback: 0.0,
        }
    }

    /// - `stages`: The number of swept sections, at most the chain's `max_stages`.
    pub fn set_stages(&mut self, stages: usize) {
        let count = self.max_stages.min(stages);
        if count == self.stages {
            return;
        }
        // Every section from the end of the shorter chain on starts over, as the lags behind move with the count
        // A longer chain turns the old lags into swept sections there, a shorter one moves the lags in
        let from = self.lags_before + count.min(self.stages);
        self.states[from..].fill(0.0);
        self.taps[from..].fill(0.0);
        self.stages = count;
    }

    /// - `gain`: The feedback from the chain's output into its input.
    pub fn set_feedback(&mut self, gain: f64) {
        self.feedback = gain;
    }

    /// Sets the swept sections from the MU2000's coefficient at 44.1 kHz.
    /// - `one_minus_a`: `1 - a` of the 44.1 kHz all-pass, 0-1.
    #[inline]
    pub fn set_coefficient(&mut self, one_minus_a: f64) {
        self.swept = allpass_coefficient(one_minus_a, self.scale);
    }

    /// Runs one sample through the chain.
    /// - `x`: The input.
    ///
    /// Returns the chain's output (the last section).
    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let (lag, swept, feedback) = (self.lag, self.swept, self.feedback);
        let first = self.lags_before;
        let end = first + self.stages;
        let length = end + self.lags_after;
        let s = &mut self.states[..length];
        // Each section is y = s - a x, so the chain is gain * input + offset, which solves the loop
        let mut gain = 1.0;
        let mut offset = 0.0;
        for i in 0..length {
            let a = if i >= first && i < end { swept } else { lag };
            gain *= -a;
            offset = s[i] - a * offset;
        }
        let output = (gain * x + offset) / (1.0 - gain * feedback);
        let mut y = x + feedback * output;
        for i in 0..length {
            let a = if i >= first && i < end { swept } else { lag };
            let out = s[i] - a * y;
            let state = y + a * out;
            // A decaying state gets stuck among the subnormals, which are slow
            s[i] = if state.abs() < FLUSH { 0.0 } else { state };
            self.taps[i] = out;
            y = out;
        }
        y
    }

    pub fn clear(&mut self) {
        self.states.fill(0.0);
        self.taps.fill(0.0);
    }
}
