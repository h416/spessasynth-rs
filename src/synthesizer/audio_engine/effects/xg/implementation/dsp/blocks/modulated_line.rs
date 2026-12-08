//! A delay line read by moving taps.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/blocks/modulated_line.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_line::DelayLine;
use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::dsp::faded_read::FadedGridRead;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::XG_GRID_RATE;

/// A delay line read by moving taps, like the XG choruses, flangers, symphonic, rotary speaker, tremolo and auto
/// pan. Each tap sits at `base + depth * position + depth2 * position2` samples of 44.1 kHz, where the effect sets
/// the positions (0 to 1) from its LFOs every sample. The MU2000 interpolates such a read linearly between whole
/// 44.1 kHz samples, so each tap reads on that grid (`GridRead`), which keeps its treble loss at any rate. Its grid
/// points are flat all-pass reads, like the MU2000's whole samples where a short interpolator's treble droop would
/// add up in the feedback loops. A line whose taps feed back strongly or add up reads band-limited instead, as the
/// all-pass read's phase drift in the top octave would show there.
///
/// A change of a base or a depth crossfades over 10 ms where the MU2000 jumps. Per sample: set the positions,
/// `read` (the first `count` taps), then `write` the line's input (which may use those reads).
pub struct ModulatedLine {
    /// The reads of this sample, one per tap.
    pub output: Vec<f64>,
    /// Each tap's position on its first depth, 0 to 1, set by the effect before `read`.
    pub position: Vec<f64>,
    /// Each tap's position on its second depth, 0 to 1 (only the symphonic uses it).
    pub position2: Vec<f64>,
    line: DelayLine,
    taps: Vec<FadedGridRead>,
    longest: f64,
}

impl ModulatedLine {
    /// - `taps`: The number of taps.
    /// - `max_delay`: The longest delay of any tap, in 44.1 kHz samples.
    /// - `band_limited`: Whether the grid points read band-limited (false by default in TS).
    pub fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        taps: usize,
        max_delay: f64,
        band_limited: bool,
    ) -> Self {
        let step = sample_rate / XG_GRID_RATE;
        Self {
            output: vec![0.0; taps],
            position: vec![0.0; taps],
            position2: vec![0.0; taps],
            // Sized like a `TappedLine`, the linear read's older point is at most the whole 44.1 kHz sample above
            line: memory.line((max_delay.ceil() * step).ceil() + 2.0),
            // The taps read before the line's input is written, so the newest sample is one host sample old
            taps: vec![FadedGridRead::new(sample_rate, XG_GRID_RATE, 1.0, band_limited); taps],
            longest: max_delay,
        }
    }

    /// - `tap`: The tap.
    /// - `base`: Its delay at position 0, in 44.1 kHz samples (at least one).
    /// - `depth`: How far position 1 moves it, in 44.1 kHz samples.
    /// - `depth2`: How far `position2` 1 moves it (0 by default in TS).
    pub fn set_tap(&mut self, tap: usize, base: f64, depth: f64, depth2: f64) {
        let b = 1.0f64.max(base);
        let reach = b + depth + depth2;
        assert!(
            reach <= self.longest,
            "A tap reaching {reach} samples is longer than the line's {}.",
            self.longest
        );
        self.taps[tap].set(&self.line, b, depth, depth2);
    }

    /// Reads the first `count` taps of this sample into `output`, before the line's input is written.
    /// - `count`: How many taps to read.
    #[inline]
    pub fn read(&mut self, count: usize) {
        for t in 0..count {
            self.output[t] = self.taps[t].read(&self.line, self.position[t], self.position2[t]);
        }
    }

    /// `x` is this sample's input to the line.
    #[inline]
    pub fn write(&mut self, x: f64) {
        self.line.write(x);
    }

    pub fn clear(&mut self) {
        self.line.clear();
        self.output.fill(0.0);
    }
}
