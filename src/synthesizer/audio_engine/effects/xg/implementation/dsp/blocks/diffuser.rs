//! The density stage of the space types: a Schroeder allpass.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/blocks/diffuser.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_line::DelayLine;
use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::dsp::faded_read::{FADE_SECONDS, FadedRead};
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::FLUSH;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::XG_GRID_RATE;

/// A Schroeder allpass, `(z^-D - g) / (1 - g z^-D)`: the density stages of the space types, which spread an echo
/// into a dense burst without coloring it. Its delay sits on the 44.1 kHz grid like the MU2000's, read like a
/// `TappedLine` tap. A stage that is off passes its input through.
///
/// A new delay crossfades over 10 ms where the MU2000 jumps, from the old read to the new one inside the loop, and
/// so does a stage switched on or off, between its output and its input. A stage that is off does not write its
/// line, so it starts empty when it comes on. A new gain applies at once.
pub struct Diffuser {
    line: DelayLine,
    read: FadedRead,
    /// One 44.1 kHz sample in host samples.
    step: f64,
    fade_step: f64,
    gain: f64,
    on: bool,
    /// The weight of the stage's output, or -1 until the first sample after `clear`, which takes it from `on`.
    weight: f64,
}

impl Diffuser {
    /// - `max_delay`: The longest delay, in 44.1 kHz samples.
    /// - `band_limited`: Whether it reads band-limited (its echoes are heard one by one, false by default in TS).
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, max_delay: f64, band_limited: bool) -> Self {
        let step = sample_rate / XG_GRID_RATE;
        Self {
            line: memory.line((max_delay * step).ceil() + 2.0),
            read: FadedRead::new(sample_rate, band_limited),
            step,
            fade_step: 1.0 / (FADE_SECONDS * sample_rate),
            gain: 0.0,
            on: false,
            weight: -1.0,
        }
    }

    /// - `samples`: The delay in 44.1 kHz samples.
    /// - `gain`: The allpass gain g.
    /// - `on`: False passes the input through.
    pub fn set(&mut self, samples: f64, gain: f64, on: bool) {
        self.gain = gain;
        if on {
            // Off, the line was not written, so it starts empty
            if !self.on && self.weight == 0.0 {
                self.line.clear();
            }
            // The read comes before the line's write, so one host sample less
            self.read.set(&self.line, 1.0f64.max(samples) * self.step - 1.0);
        }
        self.on = on;
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        if self.weight == 1.0 && self.on {
            return self.run(x);
        }
        if self.weight == 0.0 && !self.on {
            return x;
        }
        self.fade(x)
    }

    pub fn clear(&mut self) {
        self.line.clear();
        self.weight = -1.0;
    }

    /// The stage's output.
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let d = self.read.read(&self.line);
        let mut w = x + self.gain * d;
        if w.abs() < FLUSH {
            w = 0.0;
        }
        self.line.write(w);
        d - self.gain * w
    }

    /// A sample while the stage is switched on or off.
    fn fade(&mut self, x: f64) -> f64 {
        if self.weight < 0.0 {
            self.weight = if self.on { 1.0 } else { 0.0 };
            return if self.on { self.run(x) } else { x };
        }
        let step = if self.on { self.fade_step } else { -self.fade_step };
        self.weight = 0.0f64.max(1.0f64.min(self.weight + step));
        x + self.weight * (self.run(x) - x)
    }
}
