//! The line of the delays: a DC blocked input read at several taps, one tap feeding back through the HF damp.
//! Ported from: src/synthesizer/audio_engine/effects/gs/implementation/dsp/blocks/delay.ts
use crate::synthesizer::audio_engine::effects::gs::implementation::dsp::hardware::{DC_BLOCKER_HZ, HARDWARE_RATE};

use crate::synthesizer::audio_engine::effects::dsp::faded_read::FadedGridRead;
use crate::synthesizer::audio_engine::effects::dsp::delay_line::DelayLine;
use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::FirstOrderFilter;

/// The line of the delays: the input (with the feedback the effect adds to it) through a DC blocker into one line,
/// read at several taps. One tap feeds back through the HF damp.
///
/// On the hardware the feedback is the damped tap of the previous sample. Here it is the tap read one 32 kHz sample
/// further back through its own copy of the damp, which is the same signal at every rate.
/// The taps the columns give are whole 32 kHz samples. A tap between them (Time Ctrl Delay's slewing one) mixes the
/// two neighbors linearly like the hardware (`GridRead`). The feedback tap reads band-limited, as the all-pass read's
/// phase drift in the top octave would add up over the repeats. A tap change crossfades unless `set_crossfade` turned
/// it off.
pub struct Delay {
    /// The reads of this sample, through the damp when `set_damp_taps` is on.
    pub output: Vec<f64>,
    line: DelayLine,
    dc_blocker: FirstOrderFilter,
    damp_taps: Vec<FirstOrderFilter>,
    damp_feedback: FirstOrderFilter,
    reads: Vec<FadedGridRead>,
    /// The tap that feeds back through the damp, and its read.
    feedback_tap: usize,
    feedback_read: FadedGridRead,
    crossfades: bool,
    damped: bool,
}

impl Delay {
    /// `taps` is the number of taps, `max_delay` the longest tap in ms, `feedback_tap` the tap that feeds back through
    /// the damp (0 by default in TS).
    pub fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        taps: usize,
        max_delay: f64,
        feedback_tap: usize,
    ) -> Self {
        // One 32 kHz sample in host samples
        let step = sample_rate / HARDWARE_RATE;
        let line = memory.line(((max_delay * sample_rate) / 1000.0 + 3.0 * step).ceil());
        let mut dc_blocker = FirstOrderFilter::new(sample_rate);
        dc_blocker.set_high_pass(DC_BLOCKER_HZ, 1.0);
        let damp_taps = (0..taps).map(|_| FirstOrderFilter::new(sample_rate)).collect();
        Self {
            output: vec![0.0; taps],
            line,
            dc_blocker,
            damp_taps,
            damp_feedback: FirstOrderFilter::new(sample_rate),
            reads: vec![FadedGridRead::new(sample_rate, HARDWARE_RATE, 0.0, false); taps],
            feedback_tap,
            // Read before the write, so one host sample less
            feedback_read: FadedGridRead::new(sample_rate, HARDWARE_RATE, 1.0, true),
            crossfades: true,
            damped: false,
        }
    }

    /// Sets a tap's delay in ms.
    pub fn set_tap(&mut self, tap: usize, ms: f64) {
        let samples = ms * 32.0;
        if self.crossfades {
            self.reads[tap].set(&self.line, samples, 0.0, 0.0);
            // Its position is how many samples later the feedback reads
            if tap == self.feedback_tap {
                self.feedback_read.set(&self.line, samples, 1.0, 0.0);
            }
        } else {
            self.reads[tap].jump(samples, 0.0);
            if tap == self.feedback_tap {
                self.feedback_read.jump(samples, 1.0);
            }
        }
    }

    /// Crossfade tap changes (on by default). Off for a tap that slews by itself.
    pub fn set_crossfade(&mut self, on: bool) {
        self.crossfades = on;
    }

    /// Damp every output tap (a single tap delay's echo is the damped one), not only the feedback.
    pub fn set_damp_taps(&mut self, on: bool) {
        self.damped = on;
    }

    /// The HF damp corner in Hz, infinite for Bypass.
    pub fn set_hf_damp(&mut self, frequency: f64) {
        for damp in &mut self.damp_taps {
            if frequency == f64::INFINITY {
                damp.set_off();
            } else {
                damp.set_damp(frequency, HARDWARE_RATE);
            }
        }
        if frequency == f64::INFINITY {
            self.damp_feedback.set_off();
        } else {
            self.damp_feedback.set_damp(frequency, HARDWARE_RATE);
        }
    }

    /// The damped feedback tap some 32 kHz samples ago (the hardware's loop takes one, 1 by default in TS).
    /// Call it once per sample, before `process`.
    #[inline]
    pub fn feedback(&mut self, samples: f64) -> f64 {
        let y = self.feedback_read.read(&self.line, samples, 0.0);
        self.damp_feedback.process(y)
    }

    /// `x` is the input sample, the feedback included.
    #[inline]
    pub fn process(&mut self, x: f64) {
        let input = self.dc_blocker.process(x);
        self.line.write(input);
        for i in 0..self.output.len() {
            let y = self.reads[i].read(&self.line, 0.0, 0.0);
            self.output[i] = if self.damped { self.damp_taps[i].process(y) } else { y };
        }
    }

    pub fn clear(&mut self) {
        self.line.clear();
        self.dc_blocker.clear();
        for damp in &mut self.damp_taps {
            damp.clear();
        }
        self.damp_feedback.clear();
        self.output.fill(0.0);
    }
}
