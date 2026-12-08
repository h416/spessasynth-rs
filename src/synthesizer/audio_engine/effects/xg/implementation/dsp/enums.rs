//! The blocks, Dry/Wet laws and room decays of the XG types.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/enums.ts

/// The blocks an XG type can run in: the reverb and chorus blocks (system connection only), the variation block
/// (system or insertion connection) and the insertion blocks. The MU2000 runs some types a little differently per
/// block, so every type knows its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XGBlock {
    Reverb,
    Chorus,
    Variation,
    Insertion,
}

/// The law of a type's Dry/Wet parameter (10) in the insertion connection: none (the effect alone, the types
/// without Dry/Wet), the balance law or the equal power law (`levels.rs`). The system connection is all wet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XGMixLaw {
    None,
    Balance,
    EqualPower,
}

/// How a dimension of a shaped room (WHITE ROOM, TUNNEL, CANYON, BASEMENT) decays against the room's reverb time:
/// evenly, longer or shorter (`room_reverb_time`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XGRoomDecay {
    Even,
    Longer,
    Shorter,
}
