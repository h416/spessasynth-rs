//! SysEx address maps and drum map numbers.
//! Ported from: src/midi/midi_tools/sysex_data.ts
//!
//! Only the drum map numbers and `is_whole_parameter_message` are on the WAV rendering path; the address maps are
//! used by the MIDI editor (not ported).

/// If a GS or XG parameter message has its three address bytes and its first data byte, all of them 7-bit.
/// A message cut off before its data can have F7 or nothing there, which would be read as the value.
/// The bytes after the first data byte aren't checked: files write a checksum above 127, two F7 bytes or the next
/// message without F7 in between, and those messages still set their value.
/// Testcase: bladerunner.mid, dont_cry.mid, B'z-survive.mid
/// - `syx`: The message, without F0.
/// - `address`: The index of the first address byte.
///
/// Equivalent to: isWholeParameterMessage(syx, address)
pub fn is_whole_parameter_message(syx: &[u8], address: usize) -> bool {
    syx.get(address..address + 4)
        .is_some_and(|bytes| bytes.iter().all(|&byte| byte <= 0x7f))
}

/// In GS, 0 is melodic and 1 is the first drum map.
/// Equivalent to: DEFAULT_GS_DRUM_MAP
pub const DEFAULT_GS_DRUM_MAP: u8 = 1;

/// In XG, 0 is melodic, 1 is a non-editable drum and 2 is the first drum map.
/// Equivalent to: DEFAULT_XG_DRUM_MAP
pub const DEFAULT_XG_DRUM_MAP: u8 = 2;

/// The drum map number meaning melodic (not a drum channel).
/// Shared by GS and XG.
/// Equivalent to: MELODIC_MAP
pub const MELODIC_MAP: u8 = 0;
