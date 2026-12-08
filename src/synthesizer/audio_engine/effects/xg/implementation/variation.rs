//! The default implementation of the XG variation block.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/variation.ts

use super::dsp::enums::XGBlock;
use super::dsp::xg_effect::PARAMETER_COUNT;
use super::effect::DefaultXGEffect;
use super::system_effect::{DefaultXGSystemEffect, XGSystemEffectBlockSnapshot};

/// A snapshot of the XG variation block.
/// Equivalent to: interface XGVariationBlockSnapshot
/// (extends XGVariationParameter, XGSystemEffectBlockSnapshot, XGInsertionBlockSnapshot)
#[derive(Clone, Debug, PartialEq)]
pub struct XGVariationBlockSnapshot {
    /// Equivalent to: XGSystemEffectBlockSnapshot
    pub system: XGSystemEffectBlockSnapshot,
    /// Equivalent to: insertionMode
    pub insertion_mode: bool,
    /// Equivalent to: partNumber
    pub part_number: i32,
    /// Equivalent to: sendToReverb
    pub send_to_reverb: i32,
    /// Equivalent to: sendToChorus
    pub send_to_chorus: i32,
}

/// The default implementation for XGVariationBlock.
///
/// The default type is DELAY L,C,R in the insertion connection.
/// Unknown types use the type with LSB 0, or THRU if that is missing too.
///
/// Equivalent to: class DefaultXGVariation
pub struct DefaultXGVariation {
    pub system: DefaultXGSystemEffect,
    /// Indicates if variation is in the insertion mode (CONNECTION).
    /// If `false`, then variation is in the `system` mode.
    insertion: bool,
    /// The channel routed through the insertion effect, 0-based.
    /// 127 or a value that's above the current channel count means OFF.
    part: i32,
    /// The amount of variation being sent to the reverb effect (system mode only).
    /// 0 is none, 64 is -3 dB and 127 is +3 dB.
    pub send_to_reverb: i32,
    /// The amount of variation being sent to the chorus effect (system mode only).
    /// 0 is none, 64 is -3 dB and 127 is +3 dB.
    pub send_to_chorus: i32,
}

impl DefaultXGVariation {
    /// Constructs a new default XG variation processor.
    pub fn new(sample_rate: f64, max_buffer_size: usize) -> Self {
        Self {
            system: DefaultXGSystemEffect::new(DefaultXGEffect::new(
                XGBlock::Variation,
                0x05_00,
                0x40_00,
                PARAMETER_COUNT as i32,
                sample_rate,
                max_buffer_size,
            )),
            insertion: true,
            part: 127,
            send_to_reverb: 0,
            send_to_chorus: 0,
        }
    }

    /// Equivalent to: get insertionMode
    pub fn insertion_mode(&self) -> bool {
        self.insertion
    }

    /// Equivalent to: set insertionMode
    pub fn set_insertion_mode(&mut self, insertion: bool) {
        if insertion != self.insertion {
            self.system.effect.clear();
        }
        self.insertion = insertion;
    }

    /// Equivalent to: get partNumber
    pub fn part_number(&self) -> i32 {
        self.part
    }

    /// Equivalent to: set partNumber
    pub fn set_part_number(&mut self, part: i32) {
        // The block stands still without a part, so its old echo would play on with the next one
        // The system connection does not use the part
        if part != self.part && self.insertion {
            self.system.effect.clear();
        }
        self.part = part;
    }

    pub fn reset(&mut self) {
        self.system.reset();
        self.set_insertion_mode(true);
        self.set_part_number(127);
        self.send_to_reverb = 0;
        self.send_to_chorus = 0;
    }

    pub fn get_snapshot(&self) -> XGVariationBlockSnapshot {
        XGVariationBlockSnapshot {
            system: self.system.get_snapshot(),
            insertion_mode: self.insertion,
            part_number: self.part,
            send_to_reverb: self.send_to_reverb,
            send_to_chorus: self.send_to_chorus,
        }
    }

    pub fn apply_snapshot(&mut self, snapshot: &XGVariationBlockSnapshot) {
        self.system.apply_snapshot(&snapshot.system);
        self.set_insertion_mode(snapshot.insertion_mode);
        self.set_part_number(snapshot.part_number);
        self.send_to_reverb = snapshot.send_to_reverb;
        self.send_to_chorus = snapshot.send_to_chorus;
    }

    /// Process the effect in _system_ mode and **adds** it to the output.
    /// Feeds the chorus and reverb buffers according to the send amounts.
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        chorus_left: &mut [f32],
        chorus_right: &mut [f32],
        reverb_left: &mut [f32],
        reverb_right: &mut [f32],
        start_index: usize,
        sample_count: usize,
    ) {
        self.system.effect.run(input_left, input_right, sample_count, false);
        self.system.mix_system_effect(output_left, output_right, start_index, sample_count);

        self.system
            .send_to_block(chorus_left, chorus_right, self.send_to_chorus, sample_count);
        self.system
            .send_to_block(reverb_left, reverb_right, self.send_to_reverb, sample_count);
    }

    /// Process the effect in insertion mode and **overwrites** it to the input.
    pub fn process_insertion(
        &mut self,
        input_left: &mut [f32],
        input_right: &mut [f32],
        sample_count: usize,
    ) {
        // In insertion mode, the effect output replaces the part's signal (no sends)
        // See MU128 manual page 154
        self.system.effect.insert(input_left, input_right, sample_count);
    }
}
