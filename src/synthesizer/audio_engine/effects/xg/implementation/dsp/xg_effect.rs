//! The base of every XG effect type: the 16 parameters, the connection and the Dry/Wet gains.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/xg_effect.ts

use super::enums::{XGBlock, XGMixLaw};
use super::levels::{dry_gain, wet_gain};
use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;

/// The number of effect parameters (1-16 in the specification, 0-15 here).
pub const PARAMETER_COUNT: usize = 16;

/// Dry/Wet, parameter 10 of every type that has one.
const DRY_WET: usize = 9;

/// The range of a parameter without its own entry in `ranges`.
const FULL_RANGE: (i16, i16) = (0, 127);

/// The raw parameter values (0-15, parameter 1 is 0).
pub type Parameters = [i16; PARAMETER_COUNT];

/// The lowest and highest value of each parameter. Like the MU2000, a value outside is clamped.
pub type Ranges = [(i16, i16); PARAMETER_COUNT];

/// The ranges of a type: the given `(parameter, low, high)`, the others span 0-127. The parameters count from 0
/// (0 is parameter 1), where the type docs count from 1.
pub fn ranges(entries: &[(usize, i16, i16)]) -> Ranges {
    let mut ranges = [FULL_RANGE; PARAMETER_COUNT];
    for &(parameter, low, high) in entries {
        ranges[parameter] = (low, high);
    }
    ranges
}

/// The state every XG effect type shares. TS has this as the abstract class `XGEffect`; Rust keeps the fields here and
/// the methods in the `XGEffect` trait.
pub struct XGEffectBase {
    pub sample_rate: f64,
    /// True in the variation and insertion blocks, which can run the type in the insertion connection.
    pub variation: bool,
    /// The current raw parameter values (0-15, parameter 1 is 0): 7-bit, or 14-bit for the two byte parameters.
    pub parameters: Parameters,
    /// The default parameters of this type: the values the MU2000 loads with it. The S-YXG50 loads the same for the
    /// types it has, except a lower Density on HALL 1, ROOM 2, ROOM 3 and the shaped rooms and other Reverb Times
    /// on the GM2 reverb types (HALL L, ROOM S, ROOM M, ROOM L, GM PLATE).
    defaults: Parameters,
    ranges: Ranges,
    /// The law of Dry/Wet (parameter 10). Without one the type puts out the effect alone.
    mix_law: XGMixLaw,
    /// The gains of the dry and the wet signal: Dry/Wet by `mix_law` in the insertion connection, the wet signal
    /// alone in the system connection. Set before every `update`.
    pub dry: f64,
    pub wet: f64,
    /// The connection of the last `process` call: dry plus wet (true) or the wet signal only.
    insertion_connection: bool,
}

impl XGEffectBase {
    /// - `sample_rate`: The host rate, in Hertz.
    /// - `memory`: The block's shared delay memory, for the types with delay lines.
    /// - `block`: The block the type runs in.
    pub fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        ranges: Ranges,
        mix_law: XGMixLaw,
    ) -> Self {
        // This type's lines start where every other type's do
        memory.rewind();
        Self {
            sample_rate,
            variation: block == XGBlock::Variation || block == XGBlock::Insertion,
            parameters: [0; PARAMETER_COUNT],
            defaults,
            ranges,
            mix_law,
            dry: 0.0,
            wet: 1.0,
            insertion_connection: false,
        }
    }

    /// A parameter (0-15) as a number.
    #[inline]
    pub fn p(&self, parameter: usize) -> i32 {
        self.parameters[parameter] as i32
    }
}

/// The base of every XG effect type.
///
/// It keeps the 16 parameters, clamped to the ranges the MU2000 accepts, and the connection. A type owns its
/// blocks, turns the parameters into block settings in `update` (called after every change and on a connection
/// change) and runs the blocks in `render` at the host's rate. Before `update` the base sets `dry` and `wet` from
/// Dry/Wet (parameter 10) by the type's `mix_law`.
///
/// Levels are relative to a unity THRU: in the insertion connection the output is dry plus wet with a THRU equal to
/// the input, in the system connection it is the wet signal as the MU2000 returns it compared to a THRU in the same
/// block. The block applies its return, pan and sends on top.
pub trait XGEffect {
    fn base(&self) -> &XGEffectBase;

    fn base_mut(&mut self) -> &mut XGEffectBase;

    /// Runs the blocks, overwriting the outputs.
    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    );

    /// Clears the audio state (filter states, delay lines, LFO phases).
    fn clear(&mut self);

    /// Applies the parameters and the connection to the blocks.
    fn update(&mut self);

    /// Loads the defaults and clears the audio state.
    fn reset(&mut self) {
        let base = self.base_mut();
        base.parameters = base.defaults;
        self.clear();
        self.apply();
    }

    /// - `parameter`: The parameter (0-15).
    /// - `value`: The raw value: 7-bit, or 14-bit for the two byte parameters.
    ///
    /// Returns whether the value changed.
    fn set_parameter(&mut self, parameter: i32, value: i32) -> bool {
        if parameter < 0 || parameter >= PARAMETER_COUNT as i32 {
            return false;
        }
        let parameter = parameter as usize;
        let base = self.base_mut();
        let (low, high) = base.ranges[parameter];
        let clamped = value.clamp(low as i32, high as i32) as i16;
        if clamped == base.parameters[parameter] {
            return false;
        }
        base.parameters[parameter] = clamped;
        self.apply();
        true
    }

    /// Returns a copy of the 16 clamped raw parameter values.
    fn get_snapshot(&self) -> Parameters {
        self.base().parameters
    }

    /// Processes the effect and **overwrites** the outputs. `insertion_connection` is the insertion connection (dry plus
    /// wet) instead of the system connection (wet only).
    fn process(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
        insertion_connection: bool,
    ) {
        if insertion_connection != self.base().insertion_connection {
            self.base_mut().insertion_connection = insertion_connection;
            self.apply();
        }
        self.render(input_left, input_right, output_left, output_right, sample_count);
    }

    /// Sets the Dry/Wet gains, then the type's blocks.
    fn apply(&mut self) {
        let base = self.base_mut();
        let value = base.p(DRY_WET);
        let insertion = base.insertion_connection;
        base.dry = if insertion { dry_gain(base.mix_law, value) } else { 0.0 };
        base.wet = if insertion { wet_gain(base.mix_law, value) } else { 1.0 };
        self.update();
    }
}

/// The `base` and `base_mut` of a type. The base is `self.base`, or the given field path (for a type built on a shared
/// struct).
macro_rules! xg_effect_base {
    () => {
        xg_effect_base!(base);
    };
    ($($field:ident).+) => {
        fn base(&self) -> &$crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::XGEffectBase {
            &self.$($field).+
        }

        fn base_mut(
            &mut self,
        ) -> &mut $crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::XGEffectBase {
            &mut self.$($field).+
        }
    };
}
pub(crate) use xg_effect_base;
