//! The vendor-neutral blocks that the GS and XG effects are built from.
//! Ported from: src/synthesizer/audio_engine/effects/dsp

pub mod delay_line;
pub mod delay_memory;
pub mod faded_read;
pub mod first_order_filter;
pub mod fixed_read;
pub mod grid_read;
pub mod kaiser;
pub mod lfo;
pub mod oversampler;
pub mod state_variable_filter;
pub mod svf_section;

/// `Math.round`: half-up, unlike `f64::round` (half away from zero).
#[inline]
pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}
