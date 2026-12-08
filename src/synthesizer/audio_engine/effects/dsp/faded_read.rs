//! Reads whose delay crossfades when it changes.
//! Ported from: src/synthesizer/audio_engine/effects/dsp/faded_read.ts

use super::delay_line::{DelayLine, WRITTEN_MASK};
use super::fixed_read::FixedRead;
use super::grid_read::GridRead;

/// How long a new delay fades in.
pub const FADE_SECONDS: f64 = 0.01;

/// A read whose delay crossfades when it changes: the old read fades out while the new one fades in, so a change while
/// playing does not click. A change waits for a running fade, so a sweep becomes a chain of fades. A change applies at
/// once on an empty line (after a type select or a reset), and when the read pauses before the change has faded in.
///
/// TS `abstract class Faded<Read>` keeps its line; Rust passes the line to every call. The `apply` argument of the
/// methods is the abstract `apply(read)`, which applies the settings of this read to one of its two reads.
#[derive(Clone)]
struct Faded<R> {
    /// The read with the settings in use, and the one before it, which fades out.
    current: R,
    previous: R,
    /// Whether a fade runs or waits, so `read` has to do more than read `current`.
    changing: bool,
    waiting: bool,
    /// The line's `written` at the last step of a fade, or when the change that started it came.
    seen: usize,
    /// The weight of `current` (`previous` gets the rest), 1 when no fade runs.
    gain: f64,
    step: f64,
}

impl<R> Faded<R> {
    fn new(sample_rate: f64, current: R, previous: R) -> Self {
        Self {
            current,
            previous,
            changing: false,
            waiting: false,
            seen: 0,
            gain: 1.0,
            step: 1.0 / (FADE_SECONDS * sample_rate),
        }
    }

    /// Takes new settings: at once on an empty line, through a fade otherwise.
    fn change(&mut self, line: &DelayLine, apply: impl Fn(&mut R)) {
        if line.empty() {
            self.apply_now(apply);
        } else {
            if !self.changing {
                self.seen = line.written;
            }
            self.waiting = true;
            self.changing = true;
        }
    }

    /// Takes the settings without a fade.
    fn apply_now(&mut self, apply: impl Fn(&mut R)) {
        self.waiting = false;
        self.changing = false;
        self.gain = 1.0;
        apply(&mut self.current);
    }

    /// Steps the fade, for a sample while `changing`.
    /// Returns the weight of `current` this sample, or 1 if no fade runs.
    fn fade(&mut self, line: &DelayLine, apply: impl Fn(&mut R)) -> f64 {
        let written = line.written;
        let samples = written.wrapping_sub(self.seen) & WRITTEN_MASK;
        self.seen = written;
        if samples > 1 {
            // The read paused, so it starts with the latest settings
            self.apply_now(apply);
            return 1.0;
        }
        if self.gain == 1.0 {
            if !self.waiting {
                self.changing = false;
                return 1.0;
            }
            self.waiting = false;
            std::mem::swap(&mut self.previous, &mut self.current);
            apply(&mut self.current);
            self.gain = 0.0;
        }
        let gain = self.gain;
        self.gain = 1.0f64.min(gain + self.step);
        gain
    }
}

/// A `FixedRead` whose delay crossfades when it changes.
#[derive(Clone)]
pub struct FadedRead {
    faded: Faded<FixedRead>,
    delay: f64,
}

impl FadedRead {
    /// `band_limited` is whether it reads band-limited (see `FixedRead`, false by default in TS).
    pub fn new(sample_rate: f64, band_limited: bool) -> Self {
        Self {
            faded: Faded::new(
                sample_rate,
                FixedRead::new(band_limited),
                FixedRead::new(band_limited),
            ),
            delay: 0.0,
        }
    }

    /// `delay` is the delay in samples from the newest sample.
    pub fn set(&mut self, line: &DelayLine, delay: f64) {
        // An empty line gives up a running fade, even back to the same delay
        if delay == self.delay && !line.empty() {
            return;
        }
        self.delay = delay;
        self.faded.change(line, |read| read.set(delay));
    }

    /// Reads the line once per sample.
    #[inline]
    pub fn read(&mut self, line: &DelayLine) -> f64 {
        if self.faded.changing {
            self.mix(line)
        } else {
            self.faded.current.read(line)
        }
    }

    /// Reads during a fade.
    fn mix(&mut self, line: &DelayLine) -> f64 {
        let delay = self.delay;
        let gain = self.faded.fade(line, |read| read.set(delay));
        let y = self.faded.current.read(line);
        if gain == 1.0 {
            return y;
        }
        let old = self.faded.previous.read(line);
        old + gain * (y - old)
    }
}

/// A `GridRead` whose settings crossfade when they change.
#[derive(Clone)]
pub struct FadedGridRead {
    faded: Faded<GridRead>,
    base: f64,
    depth: f64,
    depth2: f64,
}

impl FadedGridRead {
    /// `grid_rate` is the rate of the grid, `offset` the host samples taken off the delay (1 for a read before the
    /// line's write), `band_limited` whether it reads band-limited (see `FixedRead`, false by default in TS).
    pub fn new(sample_rate: f64, grid_rate: f64, offset: f64, band_limited: bool) -> Self {
        let step = sample_rate / grid_rate;
        Self {
            faded: Faded::new(
                sample_rate,
                GridRead::new(step, offset, band_limited),
                GridRead::new(step, offset, band_limited),
            ),
            base: 0.0,
            depth: 0.0,
            depth2: 0.0,
        }
    }

    /// `base` is the delay at position 0 in grid samples, `depth` how far position 1 moves it and `depth2` how far the
    /// second position at 1 moves it (both 0 by default in TS).
    pub fn set(&mut self, line: &DelayLine, base: f64, depth: f64, depth2: f64) {
        if base == self.base && depth == self.depth && depth2 == self.depth2 && !line.empty() {
            return;
        }
        self.store(base, depth, depth2);
        self.faded.change(line, |read| read.set(base, depth, depth2));
    }

    /// Takes new settings without a fade (`depth` is 0 by default in TS).
    pub fn jump(&mut self, base: f64, depth: f64) {
        self.store(base, depth, 0.0);
        self.faded.apply_now(|read| read.set(base, depth, 0.0));
    }

    /// Reads the line once per sample. The positions are on the depths (0 by default in TS).
    #[inline]
    pub fn read(&mut self, line: &DelayLine, position: f64, position2: f64) -> f64 {
        if self.faded.changing {
            self.mix(line, position, position2)
        } else {
            self.faded.current.read(line, position, position2)
        }
    }

    fn store(&mut self, base: f64, depth: f64, depth2: f64) {
        self.base = base;
        self.depth = depth;
        self.depth2 = depth2;
    }

    /// Reads during a fade.
    fn mix(&mut self, line: &DelayLine, position: f64, position2: f64) -> f64 {
        let (base, depth, depth2) = (self.base, self.depth, self.depth2);
        let gain = self.faded.fade(line, |read| read.set(base, depth, depth2));
        let y = self.faded.current.read(line, position, position2);
        if gain == 1.0 {
            return y;
        }
        let old = self.faded.previous.read(line, position, position2);
        old + gain * (y - old)
    }
}
