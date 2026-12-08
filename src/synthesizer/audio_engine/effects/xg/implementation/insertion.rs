//! The default implementation of an XG insertion block.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/insertion.ts

use super::dsp::enums::XGBlock;
use super::dsp::xg_effect::PARAMETER_COUNT;
use super::effect::{DefaultXGEffect, XGEffectBlockSnapshot};

/// A snapshot of an XG insertion block.
/// Equivalent to: interface XGInsertionBlockSnapshot
/// (extends XGInsertionParameter, XGEffectBlockSnapshot)
#[derive(Clone, Debug, PartialEq)]
pub struct XGInsertionBlockSnapshot {
    /// Equivalent to: XGEffectBlockSnapshot
    pub effect: XGEffectBlockSnapshot,
    /// Equivalent to: partNumber
    pub part_number: i32,
}

/// The default implementation for XGInsertionBlock.
///
/// The default type is DISTORTION. It has the same types as the variation block, except that `00 00` is THRU.
/// Unknown types use the type with LSB 0, or THRU if that is missing too.
///
/// Equivalent to: class DefaultXGInsertion
pub struct DefaultXGInsertion {
    pub effect: DefaultXGEffect,
    /// The channel routed through the insertion effect, 0-based.
    /// 127 or a value that's above the current channel count means OFF.
    part: i32,
}

impl DefaultXGInsertion {
    /// Constructs a new default XG insertion processor.
    pub fn new(sample_rate: f64, max_buffer_size: usize) -> Self {
        Self {
            effect: DefaultXGEffect::new(
                XGBlock::Insertion,
                0x49_00,
                0x00_00,
                PARAMETER_COUNT as i32,
                sample_rate,
                max_buffer_size,
            ),
            part: 127,
        }
    }

    /// Equivalent to: get partNumber
    pub fn part_number(&self) -> i32 {
        self.part
    }

    /// Equivalent to: set partNumber
    pub fn set_part_number(&mut self, part: i32) {
        // The block stands still without a part, so its old echo would play on with the next one
        if part != self.part {
            self.effect.clear();
        }
        self.part = part;
    }

    pub fn reset(&mut self) {
        self.effect.reset();
        self.set_part_number(127);
    }

    pub fn get_snapshot(&self) -> XGInsertionBlockSnapshot {
        XGInsertionBlockSnapshot {
            effect: self.effect.get_snapshot(),
            part_number: self.part,
        }
    }

    pub fn apply_snapshot(&mut self, snapshot: &XGInsertionBlockSnapshot) {
        self.effect.apply_snapshot(&snapshot.effect);
        self.set_part_number(snapshot.part_number);
    }

    /// Process the effect in insertion mode and **overwrites** it to the input.
    /// The DSP honors Dry/Wet in this case.
    pub fn process_insertion(
        &mut self,
        input_left: &mut [f32],
        input_right: &mut [f32],
        sample_count: usize,
    ) {
        self.effect.insert(input_left, input_right, sample_count);
    }
}
