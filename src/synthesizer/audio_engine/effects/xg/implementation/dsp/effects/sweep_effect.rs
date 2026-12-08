//! The base of the phasers and the auto wah.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/sweep_effect.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::dsp::lfo::Lfo;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::InputEQ;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{LFO_START, lfo_frequency};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, Ranges, XGEffectBase};

/// The base of the phasers and the auto wah: the stereo input EQ (parameters 6-9), which colors the dry path as
/// well, the equal power Dry/Wet (parameter 10) and the sweep. The LFO is a triangle in the value of parameter 3
/// (the phasers' offset, the auto wah's cutoff): it runs from that value up toward 127 by the depth (parameter 2),
/// and starts halfway up, rising. Each type turns the swept value into its filter (`phaser_sweep`, `wah_cutoff`).
pub struct XGSweepEffect {
    pub base: XGEffectBase,
    pub eq: InputEQ,
    pub lfo: Lfo,
    /// The sweep's bottom and its span, in values of parameter 3.
    pub bottom: f64,
    pub span: f64,
}

impl XGSweepEffect {
    pub fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        ranges: Ranges,
    ) -> Self {
        Self {
            base: XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::EqualPower),
            eq: InputEQ::new(sample_rate, 5, None),
            lfo: Lfo::new(sample_rate),
            bottom: 0.0,
            span: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.eq.clear();
        self.lfo.phase = LFO_START;
    }

    pub fn update(&mut self) {
        let base = &self.base;
        self.eq.set(&base.parameters);
        self.lfo.set_rate(lfo_frequency(base.p(0)));
        self.bottom = base.p(2) as f64;
        self.span = ((127 - base.p(2)) * base.p(1)) as f64 / 127.0;
    }
}
