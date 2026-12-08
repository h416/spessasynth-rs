//! A read at a fixed delay, through an all-pass or band-limited.
//! Ported from: src/synthesizer/audio_engine/effects/dsp/fixed_read.ts

use super::delay_line::{DelayLine, SINC_NEWER, WRITTEN_MASK, sinc_row};
use super::first_order_filter::FLUSH;

/// A read at a fixed delay. A whole delay reads its sample, a delay between samples reads through one of two reads,
/// both flat in level, so a loop keeps its decay and a tap its level at every frequency:
///
/// - The all-pass read, the cheap one: a first order Thiran all-pass, `(eta + z^-1) / (1 + eta z^-1)`, on two
///   neighboring samples. The line delays the whole samples and the all-pass the remaining 0.5 to 1.5, where its pole
///   stays within 1/3 and a transient dies within a few samples.
/// - The band-limited read (`DelayLine::read_sinc_row`), flat and exact in phase up to 0.28 of the rate, at several
///   times the cost. It serves where reads add up coherently or go around a loop many times. Close to the newest
///   sample it is a `NearRead`.
#[derive(Clone)]
pub struct FixedRead {
    /// The read of a short band-limited delay, `None` for the all-pass read.
    near: Option<NearRead>,
    /// Whether the delay is whole samples, and the newest sample read.
    whole: bool,
    at: isize,
    /// The row of the band-limited read (`sinc_row`), or `None` (-1 in TS) for another read.
    row: Option<usize>,
    eta: f64,
    /// The all-pass read's delay.
    delay: f64,
    /// The all-pass read's last output.
    state: f64,
    /// The line's `written` at the next read if the all-pass read misses no sample (`usize::MAX` for TS -1).
    next: usize,
}

impl FixedRead {
    /// `band_limited` reads through the band-limited read instead of the all-pass read (false by default in TS).
    pub fn new(band_limited: bool) -> Self {
        Self {
            near: band_limited.then(NearRead::new),
            whole: true,
            at: 0,
            row: None,
            eta: 0.0,
            delay: 0.0,
            state: 0.0,
            next: usize::MAX,
        }
    }

    /// `delay` is the delay in samples from the newest sample. The all-pass read delays at least half a sample, so
    /// under a quarter it reads the newest sample instead and from a quarter on half a sample.
    pub fn set(&mut self, delay: f64) {
        self.next = usize::MAX;
        self.row = None;
        let floor = delay.floor();
        self.whole = floor == delay;
        if self.whole {
            self.at = floor as isize;
        } else if let Some(near) = &mut self.near {
            if floor >= SINC_NEWER as f64 {
                self.at = floor as isize - SINC_NEWER as isize;
                self.row = Some(sinc_row(delay - floor));
            } else {
                near.set(delay);
            }
        } else if delay < 0.25 {
            self.whole = true;
            self.at = 0;
        } else {
            self.delay = 0.5f64.max(delay);
            let at = (self.delay - 0.5).floor();
            self.at = at as isize;
            let fraction = self.delay - at;
            self.eta = (1.0 - fraction) / (1.0 + fraction);
        }
    }

    /// Reads the line once per sample.
    #[inline]
    pub fn read(&mut self, line: &DelayLine) -> f64 {
        if self.whole {
            return line.read(self.at);
        }
        match self.row {
            Some(row) => line.read_sinc_row(self.at, row),
            None => self.read_other(line),
        }
    }

    /// Reads through the all-pass read, or a short band-limited delay.
    fn read_other(&mut self, line: &DelayLine) -> f64 {
        if let Some(near) = &self.near {
            return near.read(line);
        }
        if line.written != self.next {
            // After a new delay, a cleared line or a pause the last output is what the line had there, read linearly
            // The read then starts with a transient under the linear read's error that dies within a few samples
            self.state = line.read_linear(self.delay + 1.0);
        }
        self.next = (line.written + 1) & WRITTEN_MASK;
        let y = line.read(self.at + 1) + self.eta * (line.read(self.at) - self.state);
        // A decaying state gets stuck among the subnormals, which are slow
        self.state = if y.abs() < FLUSH { 0.0 } else { y };
        y
    }
}

/// The read of a band-limited delay under `SINC_NEWER` samples, too close to the newest sample for `read_sinc_row`: a
/// Lagrange read through the most points that can be centered on the delay, 8 from 3 samples on, 4 from one sample on
/// and 3 under that. Four points under one sample are off center and amplify by up to 1.5 dB, which a strong feedback
/// turns into growth.
#[derive(Clone)]
struct NearRead {
    /// The newest of the points, how many there are and their weights.
    first: isize,
    points: usize,
    weights: [f64; 8],
}

impl NearRead {
    fn new() -> Self {
        Self {
            first: 0,
            points: 0,
            weights: [0.0; 8],
        }
    }

    /// `delay` is the delay in samples. A negative one reads the newest sample.
    fn set(&mut self, delay: f64) {
        let whole = delay.floor();
        if whole >= 3.0 {
            self.first = whole as isize - 3;
            self.points = 8;
        } else if whole >= 1.0 {
            self.first = whole as isize - 1;
            self.points = 4;
        } else {
            self.first = 0;
            self.points = 3;
        }
        let t = 0.0f64.max(delay - self.first as f64);
        for j in 0..self.points {
            let mut w = 1.0;
            for m in 0..self.points {
                if m != j {
                    w *= (t - m as f64) / (j as f64 - m as f64);
                }
            }
            self.weights[j] = w;
        }
    }

    #[inline]
    fn read(&self, line: &DelayLine) -> f64 {
        let mut y = 0.0;
        for j in 0..self.points {
            y += self.weights[j] * line.read(self.first + j as isize);
        }
        y
    }
}
