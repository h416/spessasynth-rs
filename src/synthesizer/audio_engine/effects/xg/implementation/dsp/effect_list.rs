//! Every XG type of each block.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effect_list.ts

use super::effects::auto_wah::XGAutoWah;
use super::effects::choruses::{XGCeleste1, XGCeleste2, XGCeleste3, XGCeleste4, XGChorus1, XGChorus2, XGChorus3, XGChorus4, XGFBChorus, XGFlanger1, XGFlanger2, XGFlanger3, XGGMChorus1, XGGMChorus2, XGGMChorus3, XGGMChorus4, XGGMFlanger};
use super::effects::delays::{XGCrossDelay, XGDelayLCR, XGDelayLR, XGEcho};
use super::effects::drives::{XGAmpSimulator, XGDistortion, XGOverdrive};
use super::effects::early_reflections::{XGEarlyReflection1, XGEarlyReflection2, XGGateReverb, XGKaraoke1, XGKaraoke2, XGKaraoke3, XGReverseGate};
use super::effects::no_effect::XGNoEffect;
use super::effects::phasers::{XGPhaser1, XGPhaser2};
use super::effects::reverbs::{XGBasement, XGCanyon, XGGMPlate, XGHall1, XGHall2, XGHallL, XGHallM, XGPlate, XGRoom1, XGRoom2, XGRoom3, XGRoomL, XGRoomM, XGRoomS, XGStage1, XGStage2, XGTunnel, XGWhiteRoom};
use super::effects::rotary_speaker::XGRotarySpeaker;
use super::effects::symphonic::XGSymphonic;
use super::effects::three_band_eq::XGThreeBandEQ;
use super::effects::thru::XGThru;
use super::effects::tremolo::{XGAutoPan, XGTremolo};
use super::effects::two_band_eq::XGTwoBandEQ;
use super::enums::XGBlock;
use super::xg_effect::XGEffect;
use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;

/// Creates an XG type. All types of one block share the memory.
pub type XGEffectConstructor = fn(f64, &mut DelayMemory, XGBlock) -> Box<dyn XGEffect>;

macro_rules! constructor {
    ($t:ty) => {
        |sample_rate, memory, block| Box::new(<$t>::new(sample_rate, memory, block))
    };
}

/// The early reflection and karaoke types of the variation and insertion blocks (the S-YXG50 has the early
/// reflections only in the variation block, the MU2000 in both).
const REFLECTIONS: [(u16, XGEffectConstructor); 7] = [
    (0x09_00, constructor!(XGEarlyReflection1)),
    (0x09_01, constructor!(XGEarlyReflection2)),
    (0x0a_00, constructor!(XGGateReverb)),
    (0x0b_00, constructor!(XGReverseGate)),
    (0x14_00, constructor!(XGKaraoke1)),
    (0x14_01, constructor!(XGKaraoke2)),
    (0x14_02, constructor!(XGKaraoke3)),
];

/// The reverb types, in every block (the MU2000's variation and insertion blocks accept all of them, the S-YXG50's
/// only HALL 1 to PLATE).
const REVERBS: [(u16, XGEffectConstructor); 18] = [
    (0x01_00, constructor!(XGHall1)),
    (0x01_01, constructor!(XGHall2)),
    (0x01_06, constructor!(XGHallM)),
    (0x01_07, constructor!(XGHallL)),
    (0x02_00, constructor!(XGRoom1)),
    (0x02_01, constructor!(XGRoom2)),
    (0x02_02, constructor!(XGRoom3)),
    (0x02_05, constructor!(XGRoomS)),
    (0x02_06, constructor!(XGRoomM)),
    (0x02_07, constructor!(XGRoomL)),
    (0x03_00, constructor!(XGStage1)),
    (0x03_01, constructor!(XGStage2)),
    (0x04_00, constructor!(XGPlate)),
    (0x04_07, constructor!(XGGMPlate)),
    (0x10_00, constructor!(XGWhiteRoom)),
    (0x11_00, constructor!(XGTunnel)),
    (0x12_00, constructor!(XGCanyon)),
    (0x13_00, constructor!(XGBasement)),
];

/// The delay, modulation, drive, EQ and filter types of the variation and insertion blocks.
const EFFECTS: [(u16, XGEffectConstructor); 27] = [
    (0x05_00, constructor!(XGDelayLCR)),
    (0x06_00, constructor!(XGDelayLR)),
    (0x07_00, constructor!(XGEcho)),
    (0x08_00, constructor!(XGCrossDelay)),
    (0x41_00, constructor!(XGChorus1)),
    (0x41_01, constructor!(XGChorus2)),
    (0x41_02, constructor!(XGChorus3)),
    (0x41_08, constructor!(XGChorus4)),
    (0x42_00, constructor!(XGCeleste1)),
    (0x42_01, constructor!(XGCeleste2)),
    (0x42_02, constructor!(XGCeleste3)),
    (0x42_08, constructor!(XGCeleste4)),
    (0x43_00, constructor!(XGFlanger1)),
    (0x43_01, constructor!(XGFlanger2)),
    (0x43_08, constructor!(XGFlanger3)),
    (0x44_00, constructor!(XGSymphonic)),
    (0x45_00, constructor!(XGRotarySpeaker)),
    (0x46_00, constructor!(XGTremolo)),
    (0x47_00, constructor!(XGAutoPan)),
    (0x48_00, constructor!(XGPhaser1)),
    (0x48_08, constructor!(XGPhaser2)),
    (0x49_00, constructor!(XGDistortion)),
    (0x4a_00, constructor!(XGOverdrive)),
    (0x4b_00, constructor!(XGAmpSimulator)),
    (0x4c_00, constructor!(XGThreeBandEQ)),
    (0x4d_00, constructor!(XGTwoBandEQ)),
    (0x4e_00, constructor!(XGAutoWah)),
];

/// The types of the chorus block (inline in XG_EFFECT_TYPES in TS).
const CHORUSES: [(u16, XGEffectConstructor); 18] = [
    (0x00_00, constructor!(XGNoEffect)),
    (0x41_00, constructor!(XGChorus1)),
    (0x41_01, constructor!(XGChorus2)),
    (0x41_02, constructor!(XGChorus3)),
    (0x41_03, constructor!(XGGMChorus1)),
    (0x41_04, constructor!(XGGMChorus2)),
    (0x41_05, constructor!(XGGMChorus3)),
    (0x41_06, constructor!(XGGMChorus4)),
    (0x41_07, constructor!(XGFBChorus)),
    (0x41_08, constructor!(XGChorus4)),
    (0x42_00, constructor!(XGCeleste1)),
    (0x42_01, constructor!(XGCeleste2)),
    (0x42_02, constructor!(XGCeleste3)),
    (0x42_08, constructor!(XGCeleste4)),
    (0x43_00, constructor!(XGFlanger1)),
    (0x43_01, constructor!(XGFlanger2)),
    (0x43_07, constructor!(XGGMFlanger)),
    (0x43_08, constructor!(XGFlanger3)),
];

/// Every XG type of each block: the reverb and chorus blocks, the variation block (both connections) and the
/// insertion blocks. The insertion blocks map `00 00` to THRU, the others to NO EFFECT.
pub fn xg_effect_types(block: XGBlock) -> Vec<(u16, XGEffectConstructor)> {
    let mut types: Vec<(u16, XGEffectConstructor)> = Vec::new();
    match block {
        XGBlock::Reverb => {
            types.push((0x00_00, constructor!(XGNoEffect)));
            types.extend(REVERBS);
        }
        XGBlock::Chorus => {
            types.extend(CHORUSES);
        }
        XGBlock::Variation => {
            types.push((0x00_00, constructor!(XGNoEffect)));
            types.extend(REVERBS);
            types.extend(REFLECTIONS);
            types.push((0x40_00, constructor!(XGThru)));
            types.extend(EFFECTS);
        }
        XGBlock::Insertion => {
            types.push((0x00_00, constructor!(XGThru)));
            types.extend(REVERBS);
            types.extend(REFLECTIONS);
            types.extend(EFFECTS);
        }
    }
    types
}
