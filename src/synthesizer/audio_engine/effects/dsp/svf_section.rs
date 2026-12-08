//! A second order section as a topology preserving state variable filter.
//! Ported from: src/synthesizer/audio_engine/effects/dsp/svf_section.ts

use super::first_order_filter::{FLUSH, prewarp};

/// A second order section as a topology preserving state variable filter (the trapezoidal SVF of Zavalishin and
/// Simper): two trapezoidal integrators make the poles, and the output mixes the input, the band pass and the low pass
/// into the zeros. Each design is an analog prototype taken to the host rate with the bilinear transform, each pole and
/// zero pair prewarped at its own frequency, so a design taken from a hardware's rate comes back exactly at that rate.
///
/// The band pass holds about Q times the input at the center, and a peaking band or a band pass weighs it by the
/// damping k (1 / Q). So a new design scales the band pass state by the ratio of the dampings, and the damped band pass
/// carries on where it was. Where the output uses the low pass (a shelf, a resonant low pass) the state is only scaled
/// down. `set_mix` alone does not do this, for the hardware filters that set their mix directly.
#[derive(Clone)]
pub struct SvfSection {
    pub(crate) sample_rate: f64,
    /// The coefficients of one step for the prewarped frequency g and the damping k: `1 / (1 + g (g + k))`, times g
    /// and times g^2.
    a1: f64,
    a2: f64,
    a3: f64,
    /// The output mix of the input, the band pass and the low pass.
    m0: f64,
    m1: f64,
    m2: f64,
    /// The integrators' states.
    s1: f64,
    s2: f64,
    /// The damping of the last `set_analog` design, 0 before the first.
    k: f64,
}

impl SvfSection {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            sample_rate,
            a1: 1.0,
            a2: 0.0,
            a3: 0.0,
            m0: 1.0,
            m1: 0.0,
            m2: 0.0,
            s1: 0.0,
            s2: 0.0,
            k: 0.0,
        }
    }

    /// Passes the signal through unchanged.
    pub fn set_off(&mut self) {
        // The integrators keep running on the last poles, so a band that comes back on starts from its input
        self.m0 = 1.0;
        self.m1 = 0.0;
        self.m2 = 0.0;
    }

    /// Sets `H(s) = (n2 s^2 + n1 s + n0) / (d2 s^2 + d1 s + d0)` with `s` normalized to `2 fs` (prewarp the
    /// frequencies with `prewarp`).
    pub fn set_analog(&mut self, n2: f64, n1: f64, n0: f64, d2: f64, d1: f64, d0: f64) {
        // The poles are s^2 + k g s + g^2 over d2, and over them the input is that polynomial itself
        // Mixed with the band pass (g s over the poles) and the low pass (g^2 over them) it makes the zeros
        let g = (d0 / d2).sqrt();
        let k = d1 / (d2 * g);
        let m0 = n2 / d2;
        let m2 = n0 / d0 - m0;
        // The damped band pass carries on where it was (see the struct), the states are 0 before the first design
        // Band passes, peaking bands and notches have m2 exactly 0, their output uses no low pass
        if k > self.k || m2 == 0.0 {
            self.s1 *= self.k / k;
        }
        self.k = k;
        self.set_mix(g, k, m0, n1 / (d2 * g) - m0 * k, m2);
    }

    /// Takes the design another section was just set to, for a pair that shares one design (it is computed once).
    /// It does not scale the band pass state as `set_analog` does, so it is meant for designs set with `set_mix`.
    pub fn follow(&mut self, other: &SvfSection) {
        self.a1 = other.a1;
        self.a2 = other.a2;
        self.a3 = other.a3;
        self.m0 = other.m0;
        self.m1 = other.m1;
        self.m2 = other.m2;
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let (s1, s2) = (self.s1, self.s2);
        let v3 = x - s2;
        // The band pass and the low pass of this sample
        let v1 = self.a1 * s1 + self.a2 * v3;
        let v2 = s2 + self.a2 * s1 + self.a3 * v3;
        let next1 = 2.0 * v1 - s1;
        let next2 = 2.0 * v2 - s2;
        // A decaying state gets stuck among the subnormals, which are slow
        self.s1 = if next1.abs() < FLUSH { 0.0 } else { next1 };
        self.s2 = if next2.abs() < FLUSH { 0.0 } else { next2 };
        self.m0 * x + self.m1 * v1 + self.m2 * v2
    }

    pub fn clear(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }

    /// A peaking band. A cut is the exact inverse of the boost of the same size, so the Q belongs to the boost side.
    /// `frequency` is the center in Hz, `q` the Q of the boost (on the prewarped axis), `gain_db` the gain at the
    /// center.
    pub fn set_peaking(&mut self, frequency: f64, q: f64, gain_db: f64) {
        let g = 10f64.powf(gain_db / 20.0);
        if g >= 1.0 {
            self.set_pole_zero(frequency, q, frequency, q / g);
        } else {
            self.set_pole_zero(frequency, g * q, frequency, q);
        }
    }

    /// `H(s) = (s^2 + s wz / qz + wz^2) / (s^2 + s wp / qp + wp^2)`, unity at Nyquist.
    pub fn set_pole_zero(&mut self, pole: f64, pole_q: f64, zero: f64, zero_q: f64) {
        let wp = self.prewarp(pole);
        // A peaking band has both at one frequency
        let wz = if zero == pole { wp } else { self.prewarp(zero) };
        self.set_analog(1.0, wz / zero_q, wz * wz, 1.0, wp / pole_q, wp * wp);
    }

    /// The prewarped analog frequency, normalized to `2 fs`.
    pub fn prewarp(&self, frequency: f64) -> f64 {
        prewarp(frequency, self.sample_rate)
    }

    /// Sets the poles and the output mix directly.
    /// `g` is the prewarped frequency of the poles (normalized to `2 fs`), `k` their damping (one over their Q), `m0`
    /// the gain of the input in the output, `m1` of the band pass (`g s` over the poles), `m2` of the low pass
    /// (`g^2` over the poles).
    #[inline]
    pub(crate) fn set_mix(&mut self, g: f64, k: f64, m0: f64, m1: f64, m2: f64) {
        let a1 = 1.0 / (1.0 + g * (g + k));
        self.a1 = a1;
        self.a2 = g * a1;
        self.a3 = g * g * a1;
        self.m0 = m0;
        self.m1 = m1;
        self.m2 = m2;
    }
}
