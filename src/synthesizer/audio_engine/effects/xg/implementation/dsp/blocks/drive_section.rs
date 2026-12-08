//! The MU2000's drive section.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/blocks/drive_section.ts

use super::clip_stack::ClipStack;
use crate::synthesizer::audio_engine::effects::dsp::delay_line::DelayLine;
use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::FirstOrderFilter;
use crate::synthesizer::audio_engine::effects::dsp::fixed_read::FixedRead;
use crate::synthesizer::audio_engine::effects::dsp::svf_section::SvfSection;

/// The fixed filters of a drive: the input band (first order, unity in the pass band, 0 for none) and the output
/// low pass's Q and pass band gain (second order, its corner is a parameter).
#[derive(Clone, Copy)]
pub struct DriveVoicing {
    pub input_high_pass: f64,
    pub input_low_pass: f64,
    pub output_q: f64,
    pub output_gain: f64,
}

/// The MU2000's drive section, which DISTORTION, OVER DRIVE, AMP SIMULATOR and the auto wah's drive share: the
/// average of both inputs through the input band, the clip stack, the output low pass and two EQ sections the type
/// designs (a first order `shelf` and a second order `mid`). The type sets the gain into the stack (`drive_gain`)
/// and scales the output (with `drive_compensation` under drive 10).
///
/// Below 44.1 kHz the stack runs at twice the rate and lags, so `left` and `right` hold the input's sides delayed
/// by the same time, for the type's dry path.
pub struct DriveSection {
    /// The first order EQ section behind the output low pass: the user low shelf or a cabinet's.
    pub shelf: FirstOrderFilter,
    /// The second order EQ section behind it: the user mid band or a cabinet's.
    pub mid: SvfSection,
    /// This sample's mono input after the input high pass (before the input low pass), which DISTORTION's noise
    /// gate follows.
    pub detector: f64,
    /// This sample's input sides, delayed like the output.
    pub left: f64,
    pub right: f64,
    high_pass: FirstOrderFilter,
    low_pass: FirstOrderFilter,
    stack: ClipStack,
    output_filter: SvfSection,
    /// The delay lines of both sides, None without a latency.
    delays: Option<(DelayLine, DelayLine)>,
    /// The reads of the stack's latency on the delay lines.
    dry_left: FixedRead,
    dry_right: FixedRead,
}

impl DriveSection {
    pub fn new(sample_rate: f64) -> Self {
        let stack = ClipStack::new(sample_rate);
        let latency = stack.latency;
        let mut dry = FixedRead::new(true);
        dry.set(latency);
        Self {
            shelf: FirstOrderFilter::new(sample_rate),
            mid: SvfSection::new(sample_rate),
            detector: 0.0,
            left: 0.0,
            right: 0.0,
            high_pass: FirstOrderFilter::new(sample_rate),
            low_pass: FirstOrderFilter::new(sample_rate),
            stack,
            output_filter: SvfSection::new(sample_rate),
            delays: (latency > 0.0).then(|| {
                (
                    DelayLine::new(latency.ceil() + 8.0),
                    DelayLine::new(latency.ceil() + 8.0),
                )
            }),
            dry_left: dry.clone(),
            dry_right: dry,
        }
    }

    /// - `gain`: The small-signal gain into the clip stack.
    /// - `edge`: The edge factor (`edge_factor`).
    pub fn set_drive(&mut self, gain: f64, edge: f64) {
        self.stack.set(gain, edge);
    }

    /// - `voicing`: The fixed filters.
    /// - `low_pass`: The output low pass's corner in Hz.
    pub fn set_voicing(&mut self, voicing: &DriveVoicing, low_pass: f64) {
        if voicing.input_high_pass > 0.0 {
            self.high_pass.set_high_pass(voicing.input_high_pass, 1.0);
        } else {
            self.high_pass.set_off();
        }
        if voicing.input_low_pass > 0.0 {
            self.low_pass.set_low_pass(voicing.input_low_pass, 1.0);
        } else {
            self.low_pass.set_off();
        }
        let w = self.output_filter.prewarp(low_pass);
        self.output_filter
            .set_analog(0.0, 0.0, voicing.output_gain * w * w, 1.0, w / voicing.output_q, w * w);
    }

    /// Drives the average of both sides.
    /// - `left`: The left input.
    /// - `right`: The right input.
    ///
    /// Returns the section's output, the same for both sides.
    #[inline]
    pub fn process(&mut self, left: f64, right: f64) -> f64 {
        let x = self.high_pass.process(0.5 * (left + right));
        self.detector = x;
        let driven = self.stack.process(self.low_pass.process(x));
        let y = self
            .mid
            .process(self.shelf.process(self.output_filter.process(driven)));
        if let Some((delay_left, delay_right)) = &mut self.delays {
            delay_left.write(left);
            delay_right.write(right);
            self.left = self.dry_left.read(delay_left);
            self.right = self.dry_right.read(delay_right);
        } else {
            self.left = left;
            self.right = right;
        }
        y
    }

    pub fn clear(&mut self) {
        self.high_pass.clear();
        self.low_pass.clear();
        self.stack.clear();
        self.output_filter.clear();
        self.shelf.clear();
        self.mid.clear();
        if let Some((delay_left, delay_right)) = &mut self.delays {
            delay_left.clear();
            delay_right.clear();
        }
        self.detector = 0.0;
        self.left = 0.0;
        self.right = 0.0;
    }
}
