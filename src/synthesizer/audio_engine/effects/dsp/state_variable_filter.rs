//! A hardware's Chamberlin state variable filters redesigned at the host rate.
//! Ported from: src/synthesizer/audio_engine/effects/dsp/state_variable_filter.ts

use std::f64::consts::PI;

use super::svf_section::SvfSection;

/// The pole limit of `ChamberlinBandPass` below the reference rate, as half the bilinear angle at the host rate:
/// poles under the knee (0.19 of the host rate) keep their frequency, the ones above it bend smoothly toward the limit
/// (0.49 of it).
const POLE_KNEE: f64 = 0.6;
const POLE_RANGE: f64 = 0.49 * PI - POLE_KNEE;

/// A hardware's Chamberlin state variable filter (the Sound Canvas amp simulators run theirs at 32 kHz), which near
/// a quarter of its rate rolls off far less than its nominal analog shape. This is that filter turned back into its
/// analog prototype (the inverse bilinear transform) and designed again at the host rate, so it sounds the same at
/// any rate and is exact at the reference rate.
/// TS `StateVariableFilter extends SVFSection`; Rust wraps an `SvfSection`.
#[derive(Clone)]
pub struct StateVariableFilter {
    section: SvfSection,
    reference_rate: f64,
}

impl StateVariableFilter {
    /// `reference_rate` is the rate the hardware runs the filter at.
    pub fn new(sample_rate: f64, reference_rate: f64) -> Self {
        Self {
            section: SvfSection::new(sample_rate),
            reference_rate,
        }
    }

    /// `frequency` is the corner in Hz, `q` the resonance.
    pub fn set_high_pass(&mut self, frequency: f64, q: f64) {
        let (w, resonance, s2) = self.prototype(frequency, q);
        // The Chamberlin high pass is (1 - z^-1)^2 over its poles, 4 s^2 on the analog side
        self.section.set_analog(4.0 / s2, 0.0, 0.0, 1.0, w / resonance, w * w);
    }

    /// `frequency` is the corner in Hz, `q` the resonance.
    pub fn set_low_pass(&mut self, frequency: f64, q: f64) {
        let (w, resonance, _) = self.prototype(frequency, q);
        // The Chamberlin low pass is k^2 z^-1 over its poles: unity at DC and a real zero pair
        // It sits at +-1 on the analog side (a quarter of the reference rate on the prewarped axis)
        // It moves with the rate by frequency like the poles, which the GS amp simulators are checked with
        // The real zero of `ChamberlinBandPass` scales with the rate instead, see there
        let zero = self.section.prewarp(self.reference_rate / 4.0);
        self.section
            .set_analog(-(w * w) / (zero * zero), 0.0, w * w, 1.0, w / resonance, w * w);
    }

    pub fn set_off(&mut self) {
        self.section.set_off();
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        self.section.process(x)
    }

    pub fn clear(&mut self) {
        self.section.clear();
    }

    /// The poles of the Chamberlin filter at the reference rate on the analog side, moved to the host rate's
    /// prewarped axis. Returns `(w, resonance, s2)`.
    fn prototype(&self, frequency: f64, q: f64) -> (f64, f64, f64) {
        let k = 2.0 * ((PI * frequency) / self.reference_rate).sin();
        let dk = k / q;
        // At the reference rate the denominator is s2 s^2 + 2 dk s + k^2
        let s2 = 4.0 - 2.0 * dk - k * k;
        let w_reference = k / s2.sqrt();
        (
            self.section.prewarp((self.reference_rate / PI) * w_reference.atan()),
            (k * s2.sqrt()) / (2.0 * dk),
            s2,
        )
    }
}

/// A hardware's Chamberlin band pass swept every sample (the MU2000's auto wah runs one at 44.1 kHz),
/// `B += F (x - L - q B)`, `L += F B`, read at `B`. Its transfer function is `F (1 - z^-1)` over its poles, a peak
/// gain of `1 / q` while `F` is small.
///
/// Here that filter is turned into its analog prototype (the inverse bilinear transform: the poles, a zero at DC and a
/// real zero at a quarter of the reference rate on the prewarped axis) and run at the host rate as an `SvfSection`.
/// It is exact at the reference rate. At other rates the poles keep their frequencies, and the real zero scales with
/// the rate like the one sample of delay it comes from. Below the reference rate the poles are moved down toward 0.49
/// of the host rate above a knee at 0.19 of it (`POLE_KNEE`).
/// TS `ChamberlinBandPass extends SVFSection`; Rust wraps an `SvfSection`.
#[derive(Clone)]
pub struct ChamberlinBandPass {
    section: SvfSection,
    /// The reference rate over the host rate, which is also the real zero on the host's prewarped axis (1 at the
    /// reference rate).
    scale: f64,
}

impl ChamberlinBandPass {
    /// `reference_rate` is the rate the hardware runs the filter at.
    pub fn new(sample_rate: f64, reference_rate: f64) -> Self {
        Self {
            section: SvfSection::new(sample_rate),
            scale: reference_rate / sample_rate,
        }
    }

    /// `f` is the Chamberlin frequency coefficient F at the reference rate (0-1), `q` its damping, one over the
    /// resonance. The prototype exists while `F^2 + 2 F q < 4`, the hardware's stable range.
    pub fn set(&mut self, f: f64, q: f64) {
        // At the reference rate on the analog side the poles are s2 s^2 + 2 F q s + F^2, the zeros 2 F s (1 + s)
        let s2 = 4.0 - 2.0 * f * q - f * f;
        let root = s2.sqrt();
        let mut g = f / root;
        if self.scale != 1.0 {
            let mut angle = g.atan() * self.scale;
            if self.scale > 1.0 && angle > POLE_KNEE {
                angle = POLE_KNEE + POLE_RANGE * ((angle - POLE_KNEE) / POLE_RANGE).tanh();
            }
            g = angle.tan();
        }
        let k = (2.0 * q) / root;
        // The zeros 2 / sqrt(s2) (s / w)(1 + s) keep their shape in the host's units, as the high and band pass outputs
        let band_pass = 2.0 / root;
        let high_pass = (band_pass * g) / self.scale;
        // The high pass is the input less k times the band pass and the low pass
        self.section.set_mix(g, k, high_pass, band_pass - high_pass * k, -high_pass);
    }

    /// Equivalent to: SVFSection.follow(other)
    pub fn follow(&mut self, other: &ChamberlinBandPass) {
        self.section.follow(&other.section);
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        self.section.process(x)
    }

    pub fn clear(&mut self) {
        self.section.clear();
    }
}
