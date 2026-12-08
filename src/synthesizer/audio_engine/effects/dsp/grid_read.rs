//! A read on the grid of a hardware's rate that a position can move.
//! Ported from: src/synthesizer/audio_engine/effects/dsp/grid_read.ts

use super::delay_line::DelayLine;
use super::fixed_read::FixedRead;

/// A read on the grid of a hardware's rate: at a delay in whole grid samples it reads that sample, between them it is
/// linear like the hardware's, so a moving read keeps the hardware's treble loss at any rate. Its delay is
/// `base + depth * position + depth2 * position2` grid samples, where the positions come with every read (an LFO, a
/// window) and the rest from `set`.
///
/// Each of the two grid points is a `FixedRead` set when the read crosses a grid sample. A read that moves less than
/// one grid sample per host sample has one new point after a crossing, which starts at an interpolation weight near 0.
/// A read that jumps further has two new points.
#[derive(Clone)]
pub struct GridRead {
    /// One grid sample in host samples.
    step: f64,
    /// Host samples taken off both points.
    offset: f64,
    base: f64,
    depth: f64,
    depth2: f64,
    /// Whether the read sits on one grid sample, so its first point is all it reads.
    still: bool,
    /// The grid sample of the first point. NaN before the first read, which equals no grid sample.
    at: f64,
    /// The two grid points, which trade places as the read moves.
    first: FixedRead,
    second: FixedRead,
}

impl GridRead {
    /// `step` is one grid sample in host samples, `offset` the host samples taken off both points (1 for a read before
    /// the line's write), `band_limited` whether the points read band-limited (see `FixedRead`, false by default in
    /// TS).
    pub fn new(step: f64, offset: f64, band_limited: bool) -> Self {
        Self {
            step,
            offset,
            base: 0.0,
            depth: 0.0,
            depth2: 0.0,
            still: false,
            at: f64::NAN,
            first: FixedRead::new(band_limited),
            second: FixedRead::new(band_limited),
        }
    }

    /// `base` is the delay at position 0 in grid samples, `depth` how far position 1 moves it and `depth2` how far the
    /// second position at 1 moves it (both 0 by default in TS).
    pub fn set(&mut self, base: f64, depth: f64, depth2: f64) {
        self.base = base;
        self.depth = depth;
        self.depth2 = depth2;
        self.still = depth == 0.0 && depth2 == 0.0 && base.floor() == base;
        if self.still && base != self.at {
            self.r#move(base);
        }
    }

    /// Reads the line (written or not as `offset` says) once per sample. The positions are on the depths (0 by default
    /// in TS).
    #[inline]
    pub fn read(&mut self, line: &DelayLine, position: f64, position2: f64) -> f64 {
        if self.still {
            return self.first.read(line);
        }
        let delay = self.base + self.depth * position + self.depth2 * position2;
        let whole = delay.floor();
        if whole != self.at {
            self.r#move(whole);
        }
        let y = self.first.read(line);
        let fraction = delay - whole;
        // On a grid sample the second point weighs nothing
        if fraction == 0.0 {
            return y;
        }
        y + fraction * (self.second.read(line) - y)
    }

    /// Moves the points to a new grid sample (the one of the first point).
    fn r#move(&mut self, whole: f64) {
        let at = self.at;
        self.at = whole;
        // A point newer than the newest sample reads that sample (the pitch shifter's early reads reach -1)
        let near = 0.0f64.max(whole * self.step - self.offset);
        let far = 0.0f64.max((whole + 1.0) * self.step - self.offset);
        if whole == at + 1.0 {
            // The second point becomes the first
            std::mem::swap(&mut self.first, &mut self.second);
            self.second.set(far);
        } else if whole == at - 1.0 {
            // The first point becomes the second
            std::mem::swap(&mut self.first, &mut self.second);
            self.first.set(near);
        } else {
            self.first.set(near);
            self.second.set(far);
        }
    }
}
