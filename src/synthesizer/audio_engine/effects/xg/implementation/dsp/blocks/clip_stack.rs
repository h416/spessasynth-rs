//! The XG distortion's waveshaper: the mean of five hard clippers.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/blocks/clip_stack.ts

use crate::synthesizer::audio_engine::effects::dsp::oversampler::{OVERSAMPLER_LATENCY, Oversampler};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::XG_GRID_RATE;

/// The XG distortion's waveshaper: the mean of five hard clippers at full scale whose input gains step by the edge
/// factor, `(1/5) sum clamp(a x^j)` for j = 0-4. x = 1 clips all five at once, a plain hard clipper. x = 1.99
/// spreads their thresholds over 24 dB, a soft knee built from straight lines (`edge_factor`). The input gain is
/// divided by the curve's small-signal slope, so the edge only moves the knees and the small-signal gain stays the
/// same.
///
/// The MU2000 and the S-YXG50 run it at their own rate without oversampling, so it aliases. Here it runs at the
/// host rate, and at twice the rate below 44.1 kHz, where the aliasing would otherwise be much worse than the
/// MU2000's. The half band filters then delay it by `latency` host samples.
pub struct ClipStack {
    /// The delay of the stack in host samples (`OVERSAMPLER_LATENCY` when it runs at twice the rate, otherwise 0).
    pub latency: f64,
    shaper: Shaper,
    oversampler: Option<Oversampler>,
}

/// The gains of the clippers (fields of the class in TS).
struct Shaper {
    /// The gain in front of the stack, the small-signal slope divided out.
    gain: f64,
    /// The edge factor x and its powers, the stage gains of clippers 2-5.
    x1: f64,
    x2: f64,
    x3: f64,
    x4: f64,
}

impl ClipStack {
    pub fn new(sample_rate: f64) -> Self {
        let oversampler = (sample_rate < XG_GRID_RATE).then(Oversampler::new);
        Self {
            latency: if oversampler.is_some() { OVERSAMPLER_LATENCY } else { 0.0 },
            shaper: Shaper {
                gain: 1.0,
                x1: 1.0,
                x2: 1.0,
                x3: 1.0,
                x4: 1.0,
            },
            oversampler,
        }
    }

    /// - `gain`: The small-signal gain of the stack.
    /// - `x`: The edge factor, 1 to 1.99.
    pub fn set(&mut self, gain: f64, x: f64) {
        let s = &mut self.shaper;
        s.x1 = x;
        s.x2 = x * x;
        s.x3 = s.x2 * x;
        s.x4 = s.x3 * x;
        let slope = (1.0 + s.x1 + s.x2 + s.x3 + s.x4) / 5.0;
        s.gain = gain / slope;
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let shaper = &self.shaper;
        let a = shaper.gain * x;
        if let Some(oversampler) = &mut self.oversampler {
            oversampler.up(a);
            let first = shaper.shape(oversampler.first);
            let second = shaper.shape(oversampler.second);
            return oversampler.down(first, second);
        }
        shaper.shape(a)
    }

    pub fn clear(&mut self) {
        if let Some(oversampler) = &mut self.oversampler {
            oversampler.clear();
        }
    }
}

impl Shaper {
    #[inline]
    fn shape(&self, a: f64) -> f64 {
        let clip = |v: f64| (-1.0f64).max(1.0f64.min(v));
        0.2 * (clip(a) + clip(a * self.x1) + clip(a * self.x2) + clip(a * self.x3) + clip(a * self.x4))
    }
}
