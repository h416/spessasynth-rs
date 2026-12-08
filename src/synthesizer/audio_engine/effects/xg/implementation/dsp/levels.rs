//! The level conventions of the XG types: the input level and the Dry/Wet laws. The gains of one type (a tap against
//! its line, a measured wet/THRU ratio) stay with the type.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/levels.ts

use super::enums::XGMixLaw;
use std::f64::consts::FRAC_PI_2;

/// How loud the MU2000 feeds a part into an effect, against the part's dry signal (+6 dB). The output comes back
/// down by as much, so only a type that clips needs it. A full send in the system connection drives it as hard
/// (within 0.6 dB).
pub const INPUT_LEVEL: f64 = 2.0;

/// The balance law of a Dry/Wet parameter (the reverbs, delays, early reflections and karaoke, and the reverbs'
/// Er/Rev balance): both sides are at full level at 64 (D=W), the other side falls off with the square of the
/// distance.
/// - `value`: The Dry/Wet parameter (1-127, 0 acts as 1).
///
/// Returns the dry gain.
pub fn balance_dry(value: i32) -> f64 {
    if value > 64 {
        let x = (127 - value) as f64 / 63.0;
        x * x
    } else {
        1.0
    }
}

/// - `value`: The Dry/Wet parameter (1-127, 0 acts as 1).
///
/// Returns the wet gain of the balance law (see `balance_dry`).
pub fn balance_wet(value: i32) -> f64 {
    if value < 64 {
        let x = (value.max(1) - 1) as f64 / 63.0;
        x * x
    } else {
        1.0
    }
}

/// The dry gain of a Dry/Wet law. The equal power law (the choruses, celestes, flangers, symphonic, rotary speaker,
/// phasers, auto wah and drives) is a quarter sine crossfade, both sides at -3 dB at 64.
/// - `law`: The type's Dry/Wet law.
/// - `value`: The Dry/Wet parameter (1-127, 0 acts as 1).
///
/// Returns the dry gain in the insertion connection (0 without Dry/Wet, the effect alone).
pub fn dry_gain(law: XGMixLaw, value: i32) -> f64 {
    match law {
        XGMixLaw::Balance => balance_dry(value),
        XGMixLaw::EqualPower => (FRAC_PI_2 * ((value.max(1) - 1) as f64 / 126.0)).cos(),
        XGMixLaw::None => 0.0,
    }
}

/// The wet gain of a Dry/Wet law (see `dry_gain`).
/// - `law`: The type's Dry/Wet law.
/// - `value`: The Dry/Wet parameter (1-127, 0 acts as 1).
///
/// Returns the wet gain in the insertion connection (1 without Dry/Wet).
pub fn wet_gain(law: XGMixLaw, value: i32) -> f64 {
    match law {
        XGMixLaw::Balance => balance_wet(value),
        XGMixLaw::EqualPower => (FRAC_PI_2 * ((value.max(1) - 1) as f64 / 126.0)).sin(),
        XGMixLaw::None => 1.0,
    }
}
