//! DISTORTION, OVER DRIVE and AMP SIMULATOR.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/drives.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::{XGBlock, XGMixLaw};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, XGEffect, XGEffectBase, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::{FLUSH, FirstOrderFilter};
use crate::synthesizer::audio_engine::effects::dsp::js_round;
use crate::synthesizer::audio_engine::effects::dsp::svf_section::SvfSection;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::drive_section::{DriveSection, DriveVoicing};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{
    drive_compensation, drive_gain, edge_factor, eq_frequency, eq_gain, eq_q, level_gain,
};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::levels::INPUT_LEVEL;
use std::sync::LazyLock;

/// The gain into the clip stack at drive 127, relative to the effect's input (MU2000 measurement).
const STACK_GAIN: f64 = 2034.0 * INPUT_LEVEL;

/// The wet peak of a fully clipped signal at output level 127 and drive 10 or more (MU2000 measurement).
const STACK_LEVEL: f64 = 0.1326 / INPUT_LEVEL;

/// The noise gate (insertion blocks only), measured on the MU2000. It follows the peak of the input after the input
/// high pass (before the input low pass and the drive), holds it for a moment and then releases it toward the
/// input's level. The wet signal is muted under -64.3 dBFS, passes at full level from -57.7 dBFS on and in between
/// rises linearly with the peak, so a quiet tail fades out over about 60 ms before the cut. The cut comes 25 ms
/// after a drop from 1.3 dB over the lower threshold, 280 ms after a drop from -40 dBFS and 470 ms after one from
/// -20 dBFS.
static GATE_CLOSED: LazyLock<f64> = LazyLock::new(|| 10f64.powf(-64.3 / 20.0));
static GATE_OPEN: LazyLock<f64> = LazyLock::new(|| 10f64.powf(-57.7 / 20.0));
const GATE_HOLD_SECONDS: f64 = 0.032;
const GATE_RELEASE_DB_PER_SECOND: f64 = 101.0;

/// The gate's gain rises with this time constant when it opens, a rounded fit: the MU2000 reaches 80 % after 1.75
/// ms, this one 83 %.
const GATE_ATTACK_SECONDS: f64 = 0.001;

/// The MU2000's noise gate of the drive types: a peak follower with a hold and a one-pole release toward the
/// input's level, and a gain that goes from 0 to 1 between the two thresholds.
struct NoiseGate {
    closed: f64,
    open: f64,
    hold_length: i32,
    release: f64,
    attack: f64,
    envelope: f64,
    hold: i32,
    gain: f64,
}

impl NoiseGate {
    fn new(sample_rate: f64) -> Self {
        Self {
            closed: *GATE_CLOSED,
            open: *GATE_OPEN,
            hold_length: js_round(GATE_HOLD_SECONDS * sample_rate) as i32,
            release: 1.0 - 10f64.powf(-GATE_RELEASE_DB_PER_SECOND / 20.0 / sample_rate),
            attack: 1.0 - (-1.0 / (GATE_ATTACK_SECONDS * sample_rate)).exp(),
            envelope: 0.0,
            hold: 0,
            gain: 0.0,
        }
    }

    /// `x` is the detector's input sample. Returns the gain of the wet signal.
    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let level = x.abs();
        if level >= self.envelope {
            self.envelope = level;
            self.hold = self.hold_length;
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.envelope += (level - self.envelope) * self.release;
            if self.envelope < FLUSH {
                self.envelope = 0.0;
            }
        }
        let target = 0.0f64.max(1.0f64.min((self.envelope - self.closed) / (self.open - self.closed)));
        // It opens smoothly and closes with the envelope, which reaches the cut on its own
        self.gain = if target > self.gain {
            self.gain + (target - self.gain) * self.attack
        } else {
            target
        };
        self.gain
    }

    fn clear(&mut self) {
        self.envelope = 0.0;
        self.hold = 0;
        self.gain = 0.0;
    }
}

/// What sets the drives apart (their `update` and voicing in TS).
#[derive(Clone, Copy)]
enum DriveKind {
    /// DISTORTION and OVER DRIVE: the drive with a user low shelf and mid band after the output low pass.
    /// Equivalent to: XGDistortionBase
    Distortion(&'static DriveVoicing),
    /// Equivalent to: XGAmpSimulator
    AmpSimulator,
}

/// The base of DISTORTION, OVER DRIVE and AMP SIMULATOR: the drive section (the average of both inputs through a
/// first order input band, the clip stack between the drive gain and the output level, then the output low pass and
/// two EQ sections, the user low shelf and mid band or an amp cabinet). The wet signal reaches both sides, the dry
/// path is the plain input (equal power Dry/Wet). In the insertion blocks the noise gate mutes the wet signal of a
/// quiet input (the MU2000's variation block has no gate in either connection).
pub struct XGDriveEffect {
    base: XGEffectBase,
    kind: DriveKind,
    section: DriveSection,
    gate: NoiseGate,
    /// Whether the noise gate runs, which only the insertion blocks have.
    gated: bool,
    /// The gain of the stack's output: the output level and the stack's measured level times the wet gain.
    output: f64,
}

impl XGDriveEffect {
    fn new(
        sample_rate: f64,
        memory: &mut DelayMemory,
        block: XGBlock,
        defaults: Parameters,
        kind: DriveKind,
    ) -> Self {
        let ranges = match kind {
            // The ranges DISTORTION and OVER DRIVE share (DISTORTION_RANGES)
            DriveKind::Distortion(_) => ranges(&[
                (1, 4, 40),
                (2, 52, 76),
                (3, 34, 60),
                (6, 14, 54),
                (7, 52, 76),
                (8, 10, 120),
                (9, 1, 127),
            ]),
            DriveKind::AmpSimulator => ranges(&[(1, 0, 3), (2, 34, 60), (9, 1, 127)]),
        };
        let mut effect = Self {
            base: XGEffectBase::new(sample_rate, memory, block, defaults, ranges, XGMixLaw::EqualPower),
            kind,
            section: DriveSection::new(sample_rate),
            gate: NoiseGate::new(sample_rate),
            gated: block == XGBlock::Insertion,
            output: 0.0,
        };
        effect.reset();
        effect
    }

    /// Applies the drive, output level and edge, and the voicing's fixed filters.
    /// - `drive`: The drive parameter (0-127).
    /// - `output`: The output level parameter (0-127).
    /// - `edge`: The edge parameter (0-127).
    /// - `low_pass`: The output low pass parameter (34-60, 1 kHz to 20 kHz).
    /// - `voicing`: The type's fixed filters.
    fn update_drive(&mut self, drive: i32, output: i32, edge: i32, low_pass: i32, voicing: &DriveVoicing) {
        self.section.set_drive(STACK_GAIN * drive_gain(drive), edge_factor(edge));
        self.section.set_voicing(voicing, eq_frequency(low_pass));
        self.output = STACK_LEVEL * level_gain(output) * drive_compensation(drive) * self.base.wet;
    }
}

impl XGEffect for XGDriveEffect {
    xg_effect_base!();

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let (dry, output, gated) = (self.base.dry, self.output, self.gated);
        let Self { section, gate, .. } = self;
        for i in 0..sample_count {
            let y = section.process(input_left[i] as f64, input_right[i] as f64);
            let gate_gain = if gated {
                gate.process(INPUT_LEVEL * section.detector)
            } else {
                1.0
            };
            let w = gate_gain * output * y;
            // The dry path waits for the stack where it runs at twice the rate, so Dry/Wet does not comb
            output_left[i] = (section.left * dry + w) as f32;
            output_right[i] = (section.right * dry + w) as f32;
        }
    }

    fn clear(&mut self) {
        self.section.clear();
        self.gate.clear();
    }

    fn update(&mut self) {
        let p = self.base.parameters.map(i32::from);
        match self.kind {
            DriveKind::Distortion(voicing) => {
                self.update_drive(p[0], p[4], p[10], p[3], voicing);
                self.section
                    .shelf
                    .set_low_shelf_plateau(eq_frequency(p[1]), eq_gain(p[2]));
                self.section
                    .mid
                    .set_peaking(eq_frequency(p[6]), eq_q(p[8]), eq_gain(p[7]));
            }
            DriveKind::AmpSimulator => {
                let amp = &AMP_TYPES[p[1] as usize];
                // An amp type change keeps the filter states, as the MU2000 steps every parameter without a mute or a ramp.
                // A large output low pass drop at the same time (Off at 20 kHz to Tube at 1.1 kHz) can pop by up to 12 dB.
                // The low pass rings out the full-band signal it held for about 5 ms and the new cabinet's boosts lift it.
                // We keep that because amp type changes while playing are rare and a fade needs a second drive section.
                self.update_drive(p[0], p[3], p[10], p[2], &amp.voicing);
                (amp.cabinet)(&mut self.section.shelf, &mut self.section.mid);
            }
        }
    }
}

/// DISTORTION's input band (20 Hz-10 kHz) and its Butterworth-like output low pass.
pub const DISTORTION_VOICING: DriveVoicing = DriveVoicing {
    input_high_pass: 20.0,
    input_low_pass: 10_000.0,
    output_q: 0.7,
    output_gain: 1.0,
};

/// OVER DRIVE's narrower input band (50 Hz-3.2 kHz).
const OVERDRIVE_VOICING: DriveVoicing = DriveVoicing {
    input_high_pass: 50.0,
    input_low_pass: 3200.0,
    output_q: 0.7,
    output_gain: 1.0,
};

/// An amp type of AMP SIMULATOR: the fixed filters and the cabinet's two EQ sections.
struct AmpType {
    voicing: DriveVoicing,
    cabinet: fn(&mut FirstOrderFilter, &mut SvfSection),
}

/// The amp types as the MU2000 designs them (its coefficients): Off is unfiltered, Stack and Combo have a resonant
/// output low pass (Q 1.5, Stack 8 dB down in the pass band), the S-YXG50's Stack is a first order high shelf at
/// 2.2 kHz where the MU2000 has a second order one at 1.6 kHz.
static AMP_TYPES: LazyLock<[AmpType; 4]> = LazyLock::new(|| {
    [
        AmpType {
            // Off
            voicing: DriveVoicing {
                input_high_pass: 0.0,
                input_low_pass: 0.0,
                output_q: 0.7,
                output_gain: 1.0,
            },
            cabinet: |shelf, mid| {
                shelf.set_off();
                mid.set_off();
            },
        },
        AmpType {
            // Stack: +12 dB under 355 Hz and +12 dB over 1.6 kHz, the high shelf as two +6 dB first order sections
            voicing: DriveVoicing {
                input_high_pass: 355.0,
                input_low_pass: 5000.0,
                output_q: 1.5,
                output_gain: 10f64.powf(-8.0 / 20.0),
            },
            cabinet: |shelf, mid| {
                shelf.set_low_shelf_plateau(355.0, 12.0);
                let w = mid.prewarp(1600.0);
                let g = 10f64.powf(6.0 / 20.0);
                mid.set_analog(g * g, 2.0 * g * w, w * w, 1.0, 2.0 * w, w * w);
            },
        },
        AmpType {
            // Combo: +5 dB under 400 Hz, a -6 dB dip at 1 kHz
            voicing: DriveVoicing {
                input_high_pass: 280.0,
                input_low_pass: 7000.0,
                output_q: 1.5,
                output_gain: 1.0,
            },
            cabinet: |shelf, mid| {
                shelf.set_low_shelf_plateau(400.0, 5.0);
                mid.set_peaking(1000.0, 1.9, -6.0);
            },
        },
        AmpType {
            // Tube: +12 dB under 110 Hz, a +12 dB peak at 2.8 kHz
            voicing: DriveVoicing {
                input_high_pass: 400.0,
                input_low_pass: 2200.0,
                output_q: 0.7,
                output_gain: 1.0,
            },
            cabinet: |shelf, mid| {
                shelf.set_low_shelf_plateau(110.0, 12.0);
                mid.set_peaking(2800.0, 2.0, 12.0);
            },
        },
    ]
});

/// DISTORTION (`49 00`): the input band 20 Hz-10 kHz and a Butterworth-like output low pass.
/// Parameters: 1 drive, 2-3 low shelf frequency (32 Hz-2 kHz) and gain, 4 output low pass (1-20 kHz), 5 output
/// level, 7-9 mid frequency (100 Hz-10 kHz), gain and width, 10 Dry/Wet, 11 edge.
pub struct XGDistortion;

impl XGDistortion {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGDriveEffect {
        const DEFAULTS: Parameters = [40, 20, 72, 53, 48, 0, 43, 74, 10, 127, 120, 0, 0, 0, 0, 0];
        XGDriveEffect::new(sample_rate, memory, block, DEFAULTS, DriveKind::Distortion(&DISTORTION_VOICING))
    }
}

/// OVER DRIVE (`4A 00`): DISTORTION with a narrower input band (50 Hz-3.2 kHz) and its own defaults.
/// Parameters: as DISTORTION.
pub struct XGOverdrive;

impl XGOverdrive {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGDriveEffect {
        const DEFAULTS: Parameters = [29, 24, 68, 45, 55, 0, 41, 72, 10, 127, 104, 0, 0, 0, 0, 0];
        XGDriveEffect::new(sample_rate, memory, block, DEFAULTS, DriveKind::Distortion(&OVERDRIVE_VOICING))
    }
}

/// AMP SIMULATOR (`4B 00`): the distortion with four amp types (input band, output low pass and cabinet EQ).
/// Parameters: 1 drive, 2 amp type (Off, Stack, Combo, Tube), 3 output low pass (1-20 kHz), 4 output level, 10
/// Dry/Wet, 11 edge.
pub struct XGAmpSimulator;

impl XGAmpSimulator {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> XGDriveEffect {
        const DEFAULTS: Parameters = [39, 1, 48, 55, 0, 0, 0, 0, 0, 127, 112, 0, 0, 0, 0, 0];
        XGDriveEffect::new(sample_rate, memory, block, DEFAULTS, DriveKind::AmpSimulator)
    }
}
