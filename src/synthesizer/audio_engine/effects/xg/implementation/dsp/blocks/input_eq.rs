//! The stereo input EQ of the delays, the modulation types, the phasers and the auto wah.
//! Ported from: src/synthesizer/audio_engine/effects/xg/implementation/dsp/blocks/input_eq.ts

use crate::synthesizer::audio_engine::effects::dsp::first_order_filter::FirstOrderFilter;
use crate::synthesizer::audio_engine::effects::dsp::svf_section::SvfSection;
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::conversion::{eq_frequency, eq_gain, eq_q};
use crate::synthesizer::audio_engine::effects::xg::implementation::dsp::xg_effect::{Parameters, Ranges};

/// Adds the parameter ranges of an input EQ to a type's: the shelves (low frequency 32 Hz-2 kHz, low gain, high
/// frequency 500 Hz-16 kHz, high gain) and the mid band (frequency 100 Hz-10 kHz, gain, width).
/// - `shelves`: The first shelf parameter (0-based).
/// - `mid`: The first mid band parameter, if the type has the band.
///
/// Equivalent to: inputEQRanges(shelves, mid), which TS spreads into the type's ranges
pub fn input_eq_ranges(mut ranges: Ranges, shelves: usize, mid: Option<usize>) -> Ranges {
    ranges[shelves] = (4, 40);
    ranges[shelves + 1] = (52, 76);
    ranges[shelves + 2] = (28, 58);
    ranges[shelves + 3] = (52, 76);
    if let Some(mid) = mid {
        ranges[mid] = (14, 54);
        ranges[mid + 1] = (52, 76);
        ranges[mid + 2] = (10, 120);
    }
    ranges
}

/// The stereo input EQ of the delays, the modulation types, the phasers and the auto wah, and the whole of the
/// 2-band EQ. Per side a first order low shelf then a first order high shelf, each set at the corner on the edge of
/// its band (`set_low_shelf_plateau`), from four parameters in a row: low frequency, low gain, high frequency, high
/// gain. The modulation types put the peaking mid band of the 3-band EQ in front, from three more: frequency, gain,
/// width. The types run it on the dry path as well.
pub struct InputEQ {
    low_left: FirstOrderFilter,
    high_left: FirstOrderFilter,
    low_right: FirstOrderFilter,
    high_right: FirstOrderFilter,
    /// The first mid band parameter (0-based) and the band of both sides, None without the band.
    mid: Option<(usize, SvfSection, SvfSection)>,
    /// The first shelf parameter (0-based).
    shelves: usize,
}

impl InputEQ {
    /// - `shelves`: The first shelf parameter (0-based).
    /// - `mid`: The first mid band parameter, if the type has the band.
    pub fn new(sample_rate: f64, shelves: usize, mid: Option<usize>) -> Self {
        Self {
            low_left: FirstOrderFilter::new(sample_rate),
            high_left: FirstOrderFilter::new(sample_rate),
            low_right: FirstOrderFilter::new(sample_rate),
            high_right: FirstOrderFilter::new(sample_rate),
            mid: mid.map(|mid| (mid, SvfSection::new(sample_rate), SvfSection::new(sample_rate))),
            shelves,
        }
    }

    /// `parameters` are the type's raw parameters.
    pub fn set(&mut self, parameters: &Parameters) {
        let p = |parameter: usize| parameters[parameter] as i32;
        let s = self.shelves;
        let low_frequency = eq_frequency(p(s));
        let low_gain = eq_gain(p(s + 1));
        let high_frequency = eq_frequency(p(s + 2));
        let high_gain = eq_gain(p(s + 3));
        self.low_left.set_low_shelf_plateau(low_frequency, low_gain);
        self.low_right.set_low_shelf_plateau(low_frequency, low_gain);
        self.high_left.set_high_shelf_plateau(high_frequency, high_gain);
        self.high_right.set_high_shelf_plateau(high_frequency, high_gain);
        let Some((mid, mid_left, mid_right)) = &mut self.mid else {
            return;
        };
        let gain = eq_gain(p(*mid + 1));
        if gain == 0.0 {
            mid_left.set_off();
            mid_right.set_off();
            return;
        }
        let frequency = eq_frequency(p(*mid));
        let q = eq_q(p(*mid + 2));
        mid_left.set_peaking(frequency, q, gain);
        mid_right.set_peaking(frequency, q, gain);
    }

    #[inline]
    pub fn process_left(&mut self, x: f64) -> f64 {
        let y = match &mut self.mid {
            Some((_, mid, _)) => mid.process(x),
            None => x,
        };
        self.high_left.process(self.low_left.process(y))
    }

    #[inline]
    pub fn process_right(&mut self, x: f64) -> f64 {
        let y = match &mut self.mid {
            Some((_, _, mid)) => mid.process(x),
            None => x,
        };
        self.high_right.process(self.low_right.process(y))
    }

    pub fn clear(&mut self) {
        self.low_left.clear();
        self.high_left.clear();
        self.low_right.clear();
        self.high_right.clear();
        if let Some((_, mid_left, mid_right)) = &mut self.mid {
            mid_left.clear();
            mid_right.clear();
        }
    }
}
