//! The sample rate and the DC blocker corner of the Sound Canvas DSP.
//! Ported from: src/synthesizer/audio_engine/effects/gs/implementation/dsp/hardware.ts

/// The sample rate the Sound Canvas DSP runs at. The hardware's delays, poles and per sample laws are all set at it.
pub const HARDWARE_RATE: f64 = 32_000.0;

/// The corner of the DC blocking high pass that the delays, reverbs, drives and Lo-Fi types put on their input.
pub const DC_BLOCKER_HZ: f64 = 19.88;
