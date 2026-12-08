//! AUTO WAH: a band pass swept by an LFO, with a drive behind it.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/effects/auto_wah.ts

use crate::synthesizer::audio_engine::effects::dsp::delay_memory::DelayMemory;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::enums::XGBlock;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{XGEffect, ranges, xg_effect_base};
use crate::synthesizer::audio_engine::effects::dsp::state_variable_filter::ChamberlinBandPass;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::drive_section::{DriveSection, DriveVoicing};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::blocks::input_eq::input_eq_ranges;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{XG_GRID_RATE, drive_compensation, drive_gain, edge_factor, wah_cutoff};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::levels::INPUT_LEVEL;
use super::drives::DISTORTION_VOICING;
use super::sweep_effect::XGSweepEffect;

/// The gain into the drive's clip stack at drive 127, relative to the wah's output (MU2000 measurement,
/// DISTORTION's within 0.02 dB).
const DRIVE_STACK_GAIN: f64 = 2039.0 * INPUT_LEVEL;

/// The drive's output for a fully clipped signal at drive 10 or more (MU2000 measurement, DISTORTION's at its
/// default output level 48 within 0.05 dB).
const DRIVE_LEVEL: f64 = 0.0191 / INPUT_LEVEL;

/// The clip stack's edge, DISTORTION's default (fitted 120.3 on the MU2000).
const DRIVE_EDGE: i32 = 120;

/// The drive's input band and output low pass: DISTORTION's (with a 9 kHz output low pass) except the input high
/// pass, fitted to the MU2000 at 23 Hz where DISTORTION has 20 Hz.
const DRIVE_VOICING: DriveVoicing = DriveVoicing {
    input_high_pass: 23.0,
    ..DISTORTION_VOICING
};
const DRIVE_OUTPUT_LOW_PASS: f64 = 9000.0;

/// The drive's low shelf (corner in Hz, gain in dB), fitted to the MU2000 within 0.3 dB from 30 Hz to 1 kHz, where
/// DISTORTION's default is 200 Hz +8 dB. Its mid band is DISTORTION's default, +10 dB at 2.8 kHz with a Q of 1.
const DRIVE_SHELF: (f64, f64) = (227.0, 6.4);
const DRIVE_MID: (f64, f64, f64) = (2800.0, 1.0, 10.0);

/// AUTO WAH (`4E 00`): per side the input EQ, then a resonant band pass swept by a triangle LFO: the MU2000's
/// Chamberlin band pass at 44.1 kHz (`ChamberlinBandPass`). The sweep (`XGSweepEffect`) runs from the cutoff
/// (parameter 3) through the cutoff table (`wah_cutoff`). The resonance (parameter 4) is the band's Q times 10.
///
/// A drive above 0 (parameter 11) puts the MU2000's drive behind the wah: the average of both sides' wah outputs
/// (dry and wet mixed) is driven, and the drive's output is mixed with the wah's output by Dry/Wet once more. So at
/// Dry/Wet 64 the input, the wah, the driven input and the driven wah each come out at half level. With Dry/Wet at
/// 127 (the default) it is the driven wah alone, the same on both sides. The drive is DISTORTION's drive section at
/// its default voicing with the measured differences above (`DRIVE_*`). The MU2000 loses this path's low level and
/// low frequency content in its fixed point (a quiet 100 Hz tone through drive 32 drops out under -50 dBFS, a 1.1
/// kHz one under -93 dBFS), which is not kept.
/// Parameters: 1 LFO frequency, 2 depth, 3 cutoff, 4 resonance, 6-9 input EQ, 10 Dry/Wet, 11 drive.
pub struct XGAutoWah {
    sweep: XGSweepEffect,
    filter_left: ChamberlinBandPass,
    filter_right: ChamberlinBandPass,
    drive: DriveSection,
    driven: bool,
    /// The drive's output level.
    drive_level: f64,
    /// The filter damping.
    damping: f64,
}

impl XGAutoWah {
    pub fn new(sample_rate: f64, memory: &mut DelayMemory, block: XGBlock) -> Self {
        let defaults = [70, 56, 39, 25, 0, 28, 66, 46, 64, 127, 0, 0, 0, 0, 0, 0];
        let ranges = input_eq_ranges(ranges(&[(3, 10, 120), (9, 1, 127)]), 5, None);
        let mut drive = DriveSection::new(sample_rate);
        drive.set_voicing(&DRIVE_VOICING, DRIVE_OUTPUT_LOW_PASS);
        drive.shelf.set_low_shelf_plateau(DRIVE_SHELF.0, DRIVE_SHELF.1);
        drive.mid.set_peaking(DRIVE_MID.0, DRIVE_MID.1, DRIVE_MID.2);
        let mut effect = Self {
            sweep: XGSweepEffect::new(sample_rate, memory, block, defaults, ranges),
            filter_left: ChamberlinBandPass::new(sample_rate, XG_GRID_RATE),
            filter_right: ChamberlinBandPass::new(sample_rate, XG_GRID_RATE),
            drive,
            driven: false,
            drive_level: 0.0,
            damping: 1.0,
        };
        effect.reset();
        effect
    }
}

impl XGEffect for XGAutoWah {
    xg_effect_base!(sweep.base);

    fn render(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
        sample_count: usize,
    ) {
        let (driven, drive_level, damping) = (self.driven, self.drive_level, self.damping);
        let Self { sweep, filter_left, filter_right, drive, .. } = self;
        let XGSweepEffect { base, eq, lfo, bottom, span } = sweep;
        let (bottom, span, dry, wet) = (*bottom, *span, base.dry, base.wet);
        for i in 0..sample_count {
            let l = eq.process_left(input_left[i] as f64);
            let r = eq.process_right(input_right[i] as f64);
            let f = wah_cutoff(bottom + span * lfo.process().abs());
            // The band pass follows the sweep every sample, designed once for both sides
            // Away from 44.1 kHz that design takes a square root, an arctangent and a tangent, the type's largest cost
            // We keep it per sample, as updating it less often would step the sweep
            filter_left.set(f, damping);
            filter_right.follow(filter_left);
            let wah_left = l * dry + filter_left.process(l) * wet;
            let wah_right = r * dry + filter_right.process(r) * wet;
            if driven {
                let d = wet * (drive_level * drive.process(wah_left, wah_right));
                output_left[i] = (drive.left * dry + d) as f32;
                output_right[i] = (drive.right * dry + d) as f32;
            } else {
                output_left[i] = wah_left as f32;
                output_right[i] = wah_right as f32;
            }
        }
    }

    fn clear(&mut self) {
        self.sweep.clear();
        self.filter_left.clear();
        self.filter_right.clear();
        self.drive.clear();
    }

    fn update(&mut self) {
        self.sweep.update();
        let base = &self.sweep.base;
        self.damping = 10.0 / base.p(3) as f64;
        let drive = base.p(10);
        // The drive starts from silence when it comes on
        if drive > 0 && !self.driven {
            self.drive.clear();
        }
        self.driven = drive > 0;
        if self.driven {
            self.drive
                .set_drive(DRIVE_STACK_GAIN * drive_gain(drive), edge_factor(DRIVE_EDGE));
            self.drive_level = DRIVE_LEVEL * drive_compensation(drive);
        }
    }
}
