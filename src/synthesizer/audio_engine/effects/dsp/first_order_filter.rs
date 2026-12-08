//! A first order section designed with the bilinear transform: the tone filters, shelves and DC blockers.
//! Ported from: src/synthesizer/audio_engine/effects/dsp/first_order_filter.ts

/// Recursive states under this are flushed to zero (-600 dB, far under any signal). A one-pole decay otherwise
/// ends on a subnormal fixed point, and subnormal arithmetic is many times slower.
pub const FLUSH: f64 = 1e-30;

/// The prewarped analog frequency of a corner, normalized to `2 fs` (so the bilinear transform is
/// `s = (1 - z^-1) / (1 + z^-1)`). Corners above 0.49 fs are held there.
pub fn prewarp(frequency: f64, sample_rate: f64) -> f64 {
    ((std::f64::consts::PI * frequency.min(sample_rate * 0.49)) / sample_rate).tan()
}

/// The corner to design a bilinear filter with at the host rate so it keeps the analog prototype of the same filter
/// designed at a reference rate, where the design compresses it toward that rate's Nyquist. Exact at the reference
/// rate.
/// Equivalent to: prototypeCorner(frequency, sampleRate, referenceRate)
pub fn prototype_corner(frequency: f64, sample_rate: f64, reference_rate: f64) -> f64 {
    let prototype =
        ((std::f64::consts::PI * frequency) / reference_rate).tan() * (reference_rate / sample_rate);
    (prototype.atan() * sample_rate) / std::f64::consts::PI
}

/// The coefficient `a` of a first order all-pass `(z^-1 - a) / (1 - a z^-1)` at the host rate that delays low
/// frequencies by the same time as the all-pass of a reference rate with the `1 - a` given. A section delays low
/// frequencies by `1 / t` samples, `t = (1 - a) / (1 + a)`. `scale` is the reference rate over the host rate.
/// Equivalent to: allpassCoefficient(oneMinusA, scale)
#[inline]
pub fn allpass_coefficient(one_minus_a: f64, scale: f64) -> f64 {
    let t = (one_minus_a / (2.0 - one_minus_a)) * scale;
    (1.0 - t) / (1.0 + t)
}

/// A first order section, `y = b0 x + b1 x[n-1] + a1 y[n-1]`, designed with the bilinear transform.
/// Tone filters, shelves and DC blockers are all this section.
#[derive(Clone)]
pub struct FirstOrderFilter {
    sample_rate: f64,
    b0: f64,
    b1: f64,
    a1: f64,
    x1: f64,
    y1: f64,
}

impl FirstOrderFilter {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            sample_rate,
            b0: 1.0,
            b1: 0.0,
            a1: 0.0,
            x1: 0.0,
            y1: 0.0,
        }
    }

    /// Passes the signal through unchanged.
    pub fn set_off(&mut self) {
        self.set(1.0, 0.0, 0.0);
    }

    /// A low pass. `frequency` is the -3 dB corner in Hz, `gain` the gain at DC (1 by default in TS).
    pub fn set_low_pass(&mut self, frequency: f64, gain: f64) {
        let t = prewarp(frequency, self.sample_rate);
        let b = (gain * t) / (1.0 + t);
        self.set(b, b, (1.0 - t) / (1.0 + t));
    }

    /// A high pass. `frequency` is the -3 dB corner in Hz, `gain` the gain at Nyquist (1 by default in TS).
    pub fn set_high_pass(&mut self, frequency: f64, gain: f64) {
        let t = prewarp(frequency, self.sample_rate);
        let b = gain / (1.0 + t);
        self.set(b, -b, (1.0 - t) / (1.0 + t));
    }

    /// A hardware's one-pole low pass without a zero, `y = (1 - B) x + B y[n-1]` at its own rate, unity at DC and
    /// -3 dB at the frequency (the Sound Canvas delays' HF damp). This is its inverse bilinear prototype (the pole
    /// plus a zero at the reference rate's Nyquist) at the host rate, exact at the reference rate.
    pub fn set_damp(&mut self, frequency: f64, reference_rate: f64) {
        let k = 2.0 - ((2.0 * std::f64::consts::PI * frequency) / reference_rate).cos();
        self.set_damp_pole(k - (k * k - 1.0).sqrt(), reference_rate);
    }

    /// The same low pass as `set_damp`, set by its pole. The GS system effects store the pole itself (the PRE-LPF is
    /// value / 8, the reverb damping one of three fixed poles), so there is no corner in Hz to convert from.
    /// `pole` is B of `y = (1 - B) x + B y[n-1]` at the reference rate.
    pub fn set_damp_pole(&mut self, pole: f64, reference_rate: f64) {
        // Normalized to twice the reference rate the prototype is (1 - B)(1 + s) / ((1 - B) + (1 + B) s)
        let scale = reference_rate / self.sample_rate;
        let gain = (1.0 - pole) / (1.0 + pole);
        self.set_analog(gain, scale, gain * scale);
    }

    /// A plain gain.
    pub fn set_gain(&mut self, gain: f64) {
        self.set(gain, 0.0, 0.0);
    }

    /// A low shelf. One corner stays at the given frequency, the gain moves the other one: a boost puts the pole
    /// at `frequency / gain`, a cut puts the zero at `frequency * gain`, so a cut is the exact inverse of a boost.
    pub fn set_low_shelf(&mut self, frequency: f64, gain_db: f64) {
        let w = prewarp(frequency, self.sample_rate);
        let g = 10f64.powf(gain_db / 20.0);
        if g >= 1.0 {
            self.set_analog(1.0, w, w / g);
        } else {
            self.set_analog(1.0, w * g, w);
        }
    }

    /// A high shelf, the mirror image of the low shelf: a boost puts the pole at `frequency * gain`, a cut puts the
    /// zero at `frequency / gain`.
    pub fn set_high_shelf(&mut self, frequency: f64, gain_db: f64) {
        let w = prewarp(frequency, self.sample_rate);
        let g = 10f64.powf(gain_db / 20.0);
        if g >= 1.0 {
            self.set_analog(g, w, w * g);
        } else {
            self.set_analog(g, w / g, w);
        }
    }

    /// A low shelf whose frequency is the corner at the edge of its band (the Yamaha convention): a boost keeps the
    /// pole there and moves the zero up to `frequency * gain`, a cut keeps the zero there and moves the pole up to
    /// `frequency / gain`, so a cut is the exact inverse of a boost.
    pub fn set_low_shelf_plateau(&mut self, frequency: f64, gain_db: f64) {
        let w = prewarp(frequency, self.sample_rate);
        let g = 10f64.powf(gain_db / 20.0);
        if g >= 1.0 {
            self.set_analog(1.0, w * g, w);
        } else {
            self.set_analog(1.0, w, w / g);
        }
    }

    /// A high shelf whose frequency is the corner at the edge of its band, the mirror image of
    /// `set_low_shelf_plateau`: the other corner moves down to `frequency / gain` for a boost and `frequency * gain`
    /// for a cut.
    pub fn set_high_shelf_plateau(&mut self, frequency: f64, gain_db: f64) {
        let w = prewarp(frequency, self.sample_rate);
        let g = 10f64.powf(gain_db / 20.0);
        if g >= 1.0 {
            self.set_analog(g, w / g, w);
        } else {
            self.set_analog(g, w, w * g);
        }
    }

    /// A general section `H(s) = k (s + zero) / (s + pole)`, for the presets that are neither shelves nor plain
    /// passes. Both corners (Hz) are prewarped, a negative zero is a zero in the right half plane.
    pub fn set_pole_zero(&mut self, zero: f64, pole: f64, k: f64) {
        self.set_analog(k, prewarp(zero, self.sample_rate), prewarp(pole, self.sample_rate));
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let mut y = self.b0 * x + self.b1 * self.x1 + self.a1 * self.y1;
        // A decaying state gets stuck among the subnormals, which are slow
        if y.abs() < FLUSH {
            y = 0.0;
        }
        self.x1 = x;
        self.y1 = y;
        y
    }

    pub fn clear(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }

    /// Sets `H(s) = k (s + zero) / (s + pole)` (normalized frequencies).
    fn set_analog(&mut self, k: f64, zero: f64, pole: f64) {
        self.set(
            (k * (1.0 + zero)) / (1.0 + pole),
            (k * (zero - 1.0)) / (1.0 + pole),
            (1.0 - pole) / (1.0 + pole),
        );
    }

    fn set(&mut self, b0: f64, b1: f64, a1: f64) {
        self.b0 = b0;
        self.b1 = b1;
        self.a1 = a1;
    }
}
