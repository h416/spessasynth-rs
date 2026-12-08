//! The delay line of every chorus and flanger: one line read at several places that an LFO moves.
//! Ported from: src/synthesizer/audio_engine/effects/gs/implementation/dsp/blocks/modulated_delay.ts
use crate::synthesizer::audio_engine::effects::gs::implementation::dsp::hardware::{DC_BLOCKER_HZ, HARDWARE_RATE};

use crate::synthesizer::audio_engine::effects::dsp::faded_read::FadedGridRead;
use super::super::js_round;
use crate::synthesizer::audio_engine::effects::dsp::delay_line::DelayLine;
use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::FirstOrderFilter;

/// The step flanger's smoother after the held LFO: a one-pole of 3.2 ms (its pole per 32 kHz sample).
const STEP_POLE: f64 = 8112.0 / 8192.0;

/// The delay line of every chorus and flanger: the input plus the feedback through a DC blocker and a tone filter
/// into one line, read at several places that an LFO moves.
///
/// Each read's delay is its pre delay plus its swing times the LFO curve. The curve is the triangle `t = |phase|`
/// (chorus) or `t^2` (flanger, which lingers near the pre delay). Each read has its own phase offset.
/// The feedback is read 0 one 32 kHz sample later, as on the hardware, where it is the previous sample's read.
///
/// The hardware interpolates linearly between its 32 kHz samples, which cuts the highs of a moving read but not of
/// a still one. So the reads do the same: a mix of two points one 32 kHz sample apart (`GridRead`). The feedback
/// read is band-limited, as the all-pass read's phase drift in the top octave would move a flanger's comb on every
/// pass, and so are the other reads of a line whose reads are summed with another line's into a near null (Space D).
pub struct ModulatedDelay {
    /// The reads of this sample.
    pub output: Vec<f64>,
    /// The tone filter in the loop (and the gain into the line), off by default.
    pub tone: FirstOrderFilter,
    line: DelayLine,
    dc_blocker: FirstOrderFilter,
    step_smoothing: f64,
    /// Each read's pre delay and swing in 32 kHz samples.
    pre_delays: Vec<f64>,
    swings: Vec<f64>,
    reads: Vec<FadedGridRead>,
    feedback_read: FadedGridRead,
    offsets: Vec<f64>,
    /// This sample's place of each read on its swing, 0 to 1.
    positions: Vec<f64>,
    /// The smoothed triangle of each read.
    smoothed: Vec<f64>,
    smoothing: f64,
    flanger: bool,
    feedback: f64,
}

impl ModulatedDelay {
    /// `reads` is the number of reads, `max_delay` the longest delay of any read (pre delay plus swing), in ms,
    /// `band_limited` whether the reads other than the feedback are band-limited too (false by default in TS).
    pub fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        reads: usize,
        max_delay: f64,
        band_limited: bool,
    ) -> Self {
        // One 32 kHz sample in host samples
        let step = sample_rate / HARDWARE_RATE;
        let step_smoothing = 1.0 - STEP_POLE.powf(1.0 / step);
        // Two more 32 kHz samples for the feedback's points
        let line = memory.line(((max_delay * sample_rate) / 1000.0 + 2.0 * step).ceil());
        let mut dc_blocker = FirstOrderFilter::new(sample_rate);
        dc_blocker.set_high_pass(DC_BLOCKER_HZ, 1.0);
        Self {
            output: vec![0.0; reads],
            tone: FirstOrderFilter::new(sample_rate),
            line,
            dc_blocker,
            step_smoothing,
            pre_delays: vec![0.0; reads],
            swings: vec![0.0; reads],
            reads: vec![FadedGridRead::new(sample_rate, HARDWARE_RATE, 0.0, band_limited); reads],
            // The feedback is read before the write, so one host sample less
            feedback_read: FadedGridRead::new(sample_rate, HARDWARE_RATE, 1.0, true),
            offsets: vec![0.0; reads],
            positions: vec![0.0; reads],
            smoothed: vec![0.0; reads],
            smoothing: 1.0,
            flanger: false,
            feedback: 0.0,
        }
    }

    /// The squared triangle instead of the triangle.
    pub fn set_curve(&mut self, flanger: bool) {
        self.flanger = flanger;
    }

    /// The DC blocker on the input, on by default (a cascaded line fed by another line's read has none).
    pub fn set_dc_blocker(&mut self, on: bool) {
        if on {
            self.dc_blocker.set_high_pass(DC_BLOCKER_HZ, 1.0);
        } else {
            self.dc_blocker.set_off();
        }
    }

    /// Sets the tone filter to a low or high pass. On the hardware they are bilinear one-poles at 32 kHz with byte
    /// coefficients: the pole is C = round(128 c) and the gain A = round(64 (1 -+ c)). That rounding moves the corner
    /// slightly and the pass band by up to 0.6 dB, both kept. `frequency` is the cutoff in Hz (the Cut column), `gain`
    /// a gain on top (1 by default in TS).
    pub fn set_tone(&mut self, high_pass: bool, frequency: f64, gain: f64) {
        let k = ((std::f64::consts::PI * frequency) / HARDWARE_RATE).tan();
        let c = (1.0 - k) / (1.0 + k);
        let pole = js_round(128.0 * c);
        let corner = (((128.0 - pole) / (128.0 + pole)).atan() * HARDWARE_RATE) / std::f64::consts::PI;
        if high_pass {
            self.tone
                .set_high_pass(corner, (gain * 2.0 * js_round(64.0 * (1.0 + c))) / (128.0 + pole));
        } else {
            self.tone
                .set_low_pass(corner, (gain * 2.0 * js_round(64.0 * (1.0 - c))) / (128.0 - pole));
        }
    }

    /// Smooth the triangle of each read (the step flanger, whose LFO phase is held in steps).
    pub fn set_step_smoothing(&mut self, smooth: bool) {
        self.smoothing = if smooth { self.step_smoothing } else { 1.0 };
    }

    /// The delay at the bottom of the swing of a read, in ms.
    pub fn set_pre_delay(&mut self, read: usize, ms: f64) {
        self.pre_delays[read] = ms * 32.0;
        self.place(read);
    }

    /// The swing on top of the pre delay of a read, in ms.
    pub fn set_depth(&mut self, read: usize, ms: f64) {
        self.swings[read] = ms * 32.0;
        self.place(read);
    }

    /// The LFO phase offset of a read, in degrees.
    pub fn set_phase(&mut self, read: usize, degrees: f64) {
        self.offsets[read] = degrees / 180.0;
    }

    /// The feedback gain from read 0 (negative inverts).
    pub fn set_feedback(&mut self, gain: f64) {
        self.feedback = gain;
    }

    /// `x` is the input sample, `phase` the LFO phase of this sample (-1 to 1).
    #[inline]
    pub fn process(&mut self, mut x: f64, phase: f64) {
        let smoothing = self.smoothing;
        for i in 0..self.positions.len() {
            let mut p = phase + self.offsets[i];
            if p >= 1.0 {
                p -= 2.0;
            }
            self.smoothed[i] += smoothing * (p.abs() - self.smoothed[i]);
            let t = self.smoothed[i];
            self.positions[i] = if self.flanger { t * t } else { t };
        }
        if self.feedback != 0.0 {
            x += self.feedback * self.feedback_read.read(&self.line, self.positions[0], 0.0);
        }
        let blocked = self.dc_blocker.process(x);
        let toned = self.tone.process(blocked);
        self.line.write(toned);
        for i in 0..self.output.len() {
            self.output[i] = self.reads[i].read(&self.line, self.positions[i], 0.0);
        }
    }

    pub fn clear(&mut self) {
        self.line.clear();
        self.dc_blocker.clear();
        self.tone.clear();
        self.output.fill(0.0);
        self.smoothed.fill(0.0);
    }

    /// Sets a read's delays, and the feedback's one 32 kHz sample later.
    fn place(&mut self, read: usize) {
        let pre_delay = self.pre_delays[read];
        let swing = self.swings[read];
        self.reads[read].set(&self.line, pre_delay, swing, 0.0);
        if read == 0 {
            self.feedback_read.set(&self.line, pre_delay + 1.0, swing, 0.0);
        }
    }
}
