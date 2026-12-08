//! The LFO phase ramp and its shapes.
//! Ported from: src/synthesizer/audio_engine/effects/dsp/lfo.ts

/// The parabolic sine of an LFO phase, -1 to 1 (the Sound Canvas LFO shape).
#[inline]
pub fn parabolic_sine(phase: f64) -> f64 {
    4.0 * phase * (1.0 - phase.abs())
}

/// Wraps an LFO phase (-3 to 3) moved by an offset back to -1..1.
#[inline]
pub fn wrap_phase(phase: f64) -> f64 {
    if phase >= 1.0 {
        phase - 2.0
    } else if phase < -1.0 {
        phase + 2.0
    } else {
        phase
    }
}

/// A raised cosine of an LFO phase (-1 to 1): 0 at phase 0, 1 half a cycle later, like the triangle (`phase.abs()`).
/// The cosine is a Taylor polynomial on the nearer quarter cycle, within 1e-8 of the exact one.
#[inline]
pub fn raised_cosine(phase: f64) -> f64 {
    let a = phase.abs();
    // Past a quarter cycle the cosine is minus the one of the rest of the half cycle
    let u = std::f64::consts::PI * if a > 0.5 { 1.0 - a } else { a };
    let x = u * u;
    let c = 1.0
        + x * (-1.0 / 2.0
            + x * (1.0 / 24.0
                + x * (-1.0 / 720.0
                    + x * (1.0 / 40_320.0 + x * (-1.0 / 3_628_800.0 + x / 479_001_600.0)))));
    if a > 0.5 { 0.5 + 0.5 * c } else { 0.5 - 0.5 * c }
}

/// A near sine bent from the triangle of an LFO phase (-1 to 1, the Yamaha MU2000's shape): the cubic
/// `(3 t - t^3) / 2` of the triangle `t` (-1 to 1). 0 at phase 0, 1 half a cycle later.
#[inline]
pub fn bent_triangle(phase: f64) -> f64 {
    let t = 2.0 * phase.abs() - 1.0;
    0.5 + 0.25 * t * (3.0 - t * t)
}

/// An LFO phase: a ramp over -1 to 1 per cycle.
/// The blocks take what they need from it (the triangle is its absolute value).
#[derive(Clone)]
pub struct Lfo {
    /// The phase of this sample, -1 to 1.
    pub phase: f64,
    sample_rate: f64,
    increment: f64,
}

impl Lfo {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            phase: 0.0,
            sample_rate,
            increment: 0.0,
        }
    }

    pub fn set_rate(&mut self, hz: f64) {
        self.increment = (2.0 * hz) / self.sample_rate;
    }

    #[inline]
    pub fn process(&mut self) -> f64 {
        let mut phase = self.phase + self.increment;
        if phase >= 1.0 {
            phase -= 2.0;
        }
        self.phase = phase;
        phase
    }

    pub fn clear(&mut self) {
        self.phase = 0.0;
    }
}
