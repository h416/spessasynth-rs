//! The default implementation of a single XG effect block.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/effect.ts

use super::dsp::effect_list::xg_effect_types;
use super::dsp::enums::XGBlock;
use super::dsp::xg_effect::{PARAMETER_COUNT, XGEffect};
use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;

/// A snapshot of an XG effect block.
/// Equivalent to: interface XGEffectBlockSnapshot
#[derive(Clone, Debug, PartialEq)]
pub struct XGEffectBlockSnapshot {
    /// The type of the processor.
    pub r#type: u16,
    /// The 16 parameter values for this effect block.
    pub params: [i16; 16],
}

/// The default implementation for XGEffectBlock.
///
/// This struct represents a single XG effect block.
/// Each block contains a specific processor and may be an insertion or system effect.
/// This struct does the mixing and routing of the effect.
///
/// Equivalent to: abstract class DefaultXGEffect
pub struct DefaultXGEffect {
    /// The output of the current type, filled by `run`.
    pub output_left: Vec<f32>,
    pub output_right: Vec<f32>,
    /// The types of this block (effect type, processor).
    effects: Vec<(u16, Box<dyn XGEffect>)>,
    /// The type that runs if the selected one and its basic type (LSB 0) are missing, an index into `effects`.
    fallback: usize,
    /// The current type, an index into `effects`.
    effect: usize,
    default_type: u16,
    r#type: u16,
    /// If a parameter was changed since the type was loaded.
    edited: bool,
    /// The first parameter (0-based) this block ignores. In TS the chorus block overrides `setParameter` for this,
    /// which `applySnapshot` calls too.
    ignored_parameters: i32,
}

impl DefaultXGEffect {
    /// Initializes the new XG effect block.
    /// - `block`: The kind of this block.
    /// - `default_type`: The default effect type.
    /// - `fallback_type`: The type that runs in case the selected one is missing.
    /// - `ignored_parameters`: The first parameter (0-based) this block ignores, 16 for none.
    pub fn new(
        block: XGBlock,
        default_type: u16,
        fallback_type: u16,
        ignored_parameters: i32,
        sample_rate: f64,
        max_buffer_size: usize,
    ) -> Self {
        // Only one type runs at a time, so they all share one delay memory
        let mut memory = DelayMemory::new();
        let effects: Vec<(u16, Box<dyn XGEffect>)> = xg_effect_types(block)
            .into_iter()
            .map(|(effect_type, constructor)| (effect_type, constructor(sample_rate, &mut memory, block)))
            .collect();
        let find = |effect_type: u16| {
            effects
                .iter()
                .position(|(t, _)| *t == effect_type)
                .expect("The default and fallback types are in the block's list")
        };
        let fallback = find(fallback_type);
        let effect = find(default_type);
        Self {
            output_left: vec![0.0; max_buffer_size],
            output_right: vec![0.0; max_buffer_size],
            effects,
            fallback,
            effect,
            default_type,
            r#type: default_type,
            edited: false,
            ignored_parameters,
        }
    }

    /// Sets the type of the processor.
    pub fn set_type(&mut self, effect_type: u16) {
        // The MU2000 ignores a select of the type it already has, unless its parameters were edited
        if effect_type == self.r#type && !self.edited {
            return;
        }
        self.load(effect_type);
    }

    /// Gets the current 16-bit type of the processor.
    pub fn get_type(&self) -> u16 {
        self.r#type
    }

    /// Resets this block to default values, including the processor type.
    pub fn reset(&mut self) {
        self.load(self.default_type);
    }

    /// Sets the given effect parameter to the given value.
    pub fn set_parameter(&mut self, param: i32, value: i32) {
        if param >= self.ignored_parameters {
            return;
        }
        // The MU2000 does not count writing the current value as an edit
        if self.effects[self.effect].1.set_parameter(param, value) {
            self.edited = true;
        }
    }

    pub fn get_snapshot(&self) -> XGEffectBlockSnapshot {
        XGEffectBlockSnapshot { r#type: self.r#type, params: self.effects[self.effect].1.get_snapshot() }
    }

    pub fn apply_snapshot(&mut self, snapshot: &XGEffectBlockSnapshot) {
        self.load(snapshot.r#type);
        for i in 0..PARAMETER_COUNT {
            self.set_parameter(i as i32, snapshot.params[i] as i32);
        }
    }

    /// Clears what the current type was playing, its parameters stay.
    pub fn clear(&mut self) {
        self.effects[self.effect].1.clear();
    }

    /// Runs the current type into the output buffers of this block.
    /// `insertion_connection` is true if the output is the dry and the wet signal (the Dry/Wet parameter), false if it is
    /// the wet signal only.
    pub fn run(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        sample_count: usize,
        insertion_connection: bool,
    ) {
        self.effects[self.effect].1.process(
            input_left,
            input_right,
            &mut self.output_left,
            &mut self.output_right,
            sample_count,
            insertion_connection,
        );
    }

    /// Runs the current type in the insertion connection, replacing the input with its output.
    pub fn insert(&mut self, input_left: &mut [f32], input_right: &mut [f32], sample_count: usize) {
        self.run(input_left, input_right, sample_count, true);
        input_left[..sample_count].copy_from_slice(&self.output_left[..sample_count]);
        input_right[..sample_count].copy_from_slice(&self.output_right[..sample_count]);
    }

    /// Switches to a type with its defaults and an empty memory.
    fn load(&mut self, effect_type: u16) {
        self.r#type = effect_type;
        // Per the XG spec, a missing type uses its basic one (LSB 0)
        let find = |effect_type: u16| self.effects.iter().position(|(t, _)| *t == effect_type);
        self.effect = find(effect_type)
            .or_else(|| find(effect_type & 0xff_00))
            .unwrap_or(self.fallback);
        self.effects[self.effect].1.reset();
        self.edited = false;
    }
}
