//! A delay line read by fixed taps.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/blocks/tapped_line.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_line::DelayLine;
use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::dsp::faded_read::FadedRead;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::XG_GRID_RATE;

/// Which taps of a `TappedLine` read more than one sample.
#[derive(Clone, Copy, Default)]
pub struct TappedLineOptions {
    /// The taps that also read the sample one 44.1 kHz sample after them (`later`).
    pub later: &'static [usize],
    /// The taps that read band-limited (see `FixedRead`), with their later reads.
    pub band_limited: BandLimited,
}

/// Equivalent to: readonly number[] | boolean
#[derive(Clone, Copy)]
pub enum BandLimited {
    Taps(&'static [usize]),
    All(bool),
}

impl Default for BandLimited {
    fn default() -> Self {
        Self::Taps(&[])
    }
}

/// A delay line read by fixed taps: the XG delays, the reverb lines and pre delays, the reflection line. The MU2000
/// reads its taps at whole 44.1 kHz samples without interpolation, so the taps here sit on that grid: at 44.1 kHz
/// they read whole samples directly, at other rates the same instants between samples, flat like the MU2000's whole
/// samples. The nearest whole host sample is not enough there: the loops and taps of a reverb then sit up to half a
/// sample off, which moves its modes against each other, and at 48 kHz the decay of a reverb fed by its pre delay
/// comb is up to 10 % off in some octaves.
///
/// The later taps also read the sample one grid step after them (`later`), which the delays' High Damp averages in.
///
/// A tap change crossfades over 10 ms where the MU2000 jumps. Per sample: `read` the taps, then `write` the line's
/// input (which may use those reads).
pub struct TappedLine {
    /// The reads of this sample, one per tap.
    pub output: Vec<f64>,
    /// The reads one 44.1 kHz sample later than `output`, one per later tap in the order given.
    pub later: Vec<f64>,
    line: DelayLine,
    /// One 44.1 kHz sample in host samples.
    step: f64,
    taps: Vec<FadedRead>,
    /// The later reads and the tap of each.
    later_reads: Vec<FadedRead>,
    later_taps: &'static [usize],
    /// The taps read (`set_read_count`), and whether the later reads are (`set_later_reads`).
    count: usize,
    later_on: bool,
}

impl TappedLine {
    /// - `taps`: The number of taps.
    /// - `max_delay`: The longest delay of any tap, in 44.1 kHz samples.
    /// - `options`: The taps with later reads and the band-limited ones (none by default in TS).
    pub fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        taps: usize,
        max_delay: f64,
        options: TappedLineOptions,
    ) -> Self {
        let TappedLineOptions { later, band_limited } = options;
        let step = sample_rate / XG_GRID_RATE;
        // The later reads reach one grid sample further
        let line = memory.line(((max_delay + if later.is_empty() { 0.0 } else { 1.0 }) * step).ceil() + 2.0);
        let read = |tap: usize| {
            FadedRead::new(
                sample_rate,
                match band_limited {
                    BandLimited::All(all) => all,
                    BandLimited::Taps(taps) => taps.contains(&tap),
                },
            )
        };
        Self {
            output: vec![0.0; taps],
            later: vec![0.0; later.len()],
            line,
            step,
            taps: (0..taps).map(read).collect(),
            later_reads: later.iter().map(|&tap| read(tap)).collect(),
            later_taps: later,
            count: taps,
            later_on: true,
        }
    }

    /// - `tap`: The tap.
    /// - `samples`: Its delay in whole 44.1 kHz samples (at least one).
    pub fn set_tap(&mut self, tap: usize, samples: f64) {
        // The taps read before the line's input is written, so the newest sample is one host sample old
        let delay = 1.0f64.max(samples) * self.step - 1.0;
        self.taps[tap].set(&self.line, delay);
        for (i, &later_tap) in self.later_taps.iter().enumerate() {
            if later_tap == tap {
                self.later_reads[i].set(&self.line, delay + self.step);
            }
        }
    }

    /// - `count`: Only the taps under this index are read from now on (the later reads follow `set_later_reads`).
    pub fn set_read_count(&mut self, count: usize) {
        self.count = count;
    }

    /// - `on`: Whether the later reads are read from now on (off where the type weighs them 0).
    pub fn set_later_reads(&mut self, on: bool) {
        self.later_on = on;
    }

    /// Reads the taps of this sample into `output` (and `later`), before the line's input is written.
    #[inline]
    pub fn read(&mut self) {
        for i in 0..self.count {
            self.output[i] = self.taps[i].read(&self.line);
        }
        if !self.later_on {
            return;
        }
        for i in 0..self.later.len() {
            self.later[i] = self.later_reads[i].read(&self.line);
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
        self.later.fill(0.0);
    }
}
