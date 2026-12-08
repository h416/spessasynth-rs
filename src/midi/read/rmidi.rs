//! rmidi.rs
//! purpose: RIFF MIDI (RMIDI) container parser.
//! Ported from: src/midi/read/rmidi.ts
//!
//! `parse_rmidi_internal` is called by `BasicMIDI.fromArrayBuffer` (see `basic_midi.rs`) when the
//! input starts with the "RIFF" FourCC, and at the end of its own parsing calls
//! `parse_smf_internal` (`read/midi.rs`) on the SMF bytes of the RIFF `data` chunk.

use crate::midi::basic_midi::BasicMidi;
use crate::midi::read::midi::parse_smf_internal;
use crate::midi::types::RMIDInfoFourCC;
use crate::utils::byte_functions::little_endian::read_little_endian;
use crate::utils::indexed_array::IndexedByteArray;
use crate::utils::loggin::SpessaLog;
use crate::utils::riff_chunk::RIFFChunk;
use crate::utils::byte_functions::string::{read_binary_string, read_binary_string_indexed};

// ─────────────────────────────────────────────────────────────────────────────
// RMIDI (RIFF MIDI) container parsing
// ─────────────────────────────────────────────────────────────────────────────

/// Skips the zeros that some files have between or after their chunks.
/// Returns if a whole chunk header follows.
/// Equivalent to: skipZeros(data)
fn skip_zeros(data: &mut IndexedByteArray) -> bool {
    while data.current_index < data.len() && data[data.current_index] == 0 {
        data.current_index += 1;
    }
    // A RIFS header has a 64-bit size
    let header_size = if read_binary_string(data, 4, data.current_index) == "RIFS" { 12 } else { 8 };
    data.current_index + header_size <= data.len()
}

/// Loads a RIFF MIDI File (RMIDI) from given binary data.
///
/// `binary_data` must be positioned right after the initial "RIFF" FourCC has been peeked (i.e.
/// `current_index` unchanged from the caller's peek, per `BasicMidi::from_array_buffer`'s
/// contract): this function itself skips the "RIFF" FourCC + outer RIFF size (8 bytes total)
/// before reading "RMID". Validates the RMID header, extracts the raw SMF sub-chunk, scans the
/// remaining RIFF chunks for an embedded sound bank and INFO metadata, then hands the extracted
/// SMF bytes off to `parse_smf_internal` for the actual MIDI event parsing.
///
/// Equivalent to: parseRMIDIInternal(outputMIDI, binaryData, fileName)
pub fn parse_rmidi_internal(
    output_midi: &mut BasicMidi,
    binary_data: &mut IndexedByteArray,
    file_name: &str,
) -> Result<(), String> {
    // https://github.com/spessasus/sf2-rmidi-specification#readme
    // Skip size (we already verified "RIFF" if we're here).
    binary_data.current_index += 8;

    let rmid = read_binary_string_indexed(binary_data, 4);
    if rmid != "RMID" {
        SpessaLog::group_end();
        return Err(format!(
            "Invalid RMIDI Header! Expected \"RMID\", got \"{}\"",
            rmid
        ));
    }

    // The first sub-chunk must be "data" and contains the raw SMF bytes.
    let data_chunk = RIFFChunk::read(binary_data, false, true);
    if data_chunk.header != "data" {
        SpessaLog::group_end();
        return Err(format!(
            "Invalid RMIDI Chunk header! Expected \"data\", got \"{}\"",
            data_chunk.header
        ));
    }
    let mut smf_file_binary = data_chunk.data;

    let mut is_sf2_rmidi = false;
    let mut dbnk: Option<u32> = None;

    // Scan remaining RMIDI chunks for embedded sound banks and INFO metadata.
    while skip_zeros(binary_data) {
        let start_index = binary_data.current_index;
        // An SFe bank written with 64-bit sizes (RIFS) has a 12-byte header
        let rf64 = read_binary_string(binary_data, 4, start_index) == "RIFS";
        let mut current_chunk = RIFFChunk::read(binary_data, rf64, true);
        // A name with a zero byte in it can't be written back
        if current_chunk.header.chars().count() != 4 {
            SpessaLog::warn(&format!(
                "Skipping a chunk with an invalid name: \"{}\"",
                current_chunk.header
            ));
            continue;
        }

        if current_chunk.header == "RIFF" || current_chunk.header == "RIFS" {
            // The embedded chunk type is the first 4 bytes of the chunk data.
            let chunk_type = read_binary_string_indexed(&mut current_chunk.data, 4);

            // An SFe bank in a RIFF form is "SFe4" (the tracker modules embed one)
            if chunk_type == "sfbk"
                || chunk_type == "sfpk"
                || chunk_type == "SFe4"
                || chunk_type == "sfen"
                || chunk_type == "DLS "
            {
                SpessaLog::info("Found embedded soundbank!");
                // Extract the complete embedded RIFF chunk bytes (header included).
                let end = (start_index + current_chunk.header_size + current_chunk.size as usize)
                    .min(binary_data.len());
                output_midi.embedded_sound_bank =
                    Some(binary_data.slice(start_index, end).to_vec());
                if chunk_type == "DLS " {
                    // Assume bank offset of 0 by default. If we find any bank selects, then the
                    // offset is 1.
                    output_midi.is_dls_rmidi = true;
                } else {
                    is_sf2_rmidi = true;
                }
            } else {
                SpessaLog::warn(&format!("Unknown RIFF chunk: \"{}\"", chunk_type));
                // Not ported (RMIDI writer only, no effect on the MIDI-to-WAV output):
                // outputMIDI.rmidiExtraChunks.file.push(...)
            }
        } else if current_chunk.header == "LIST" {
            let list_type = read_binary_string_indexed(&mut current_chunk.data, 4);

            if list_type == "INFO" {
                SpessaLog::info("Found RMIDI INFO chunk!");
                // Iterate sub-chunks inside the INFO list.
                // The size can claim more than the file has, the data ends with the file
                while skip_zeros(&mut current_chunk.data) {
                    let info_chunk = RIFFChunk::read(&mut current_chunk.data, false, true);
                    if info_chunk.header.chars().count() != 4 {
                        SpessaLog::warn(&format!(
                            "Skipping an RMIDI Info chunk with an invalid name: \"{}\"",
                            info_chunk.header
                        ));
                        continue;
                    }
                    let info_data: Vec<u8> = info_chunk.data.to_vec();

                    let header_typed = RMIDInfoFourCC::from_str(&info_chunk.header);
                    if info_chunk.size == 0 {
                        // Empty chunks are illegal, drop them
                        SpessaLog::warn(&format!(
                            "Discarding empty RMIDI Info: {}",
                            info_chunk.header
                        ));
                        continue;
                    }
                    match header_typed {
                        Some(RMIDInfoFourCC::Inam) => {
                            output_midi
                                .rmidi_info
                                .insert("name".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Ialb) => {
                            output_midi
                                .rmidi_info
                                .insert("album".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Iprd) => {
                            output_midi
                                .rmidi_info
                                .entry("album".to_string())
                                .or_insert(info_data);
                        }
                        // Older spessasynth wrote ICRT instead of ICRD
                        Some(RMIDInfoFourCC::Icrt | RMIDInfoFourCC::Icrd) => {
                            output_midi
                                .rmidi_info
                                .insert("creationDate".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Iart) => {
                            output_midi
                                .rmidi_info
                                .insert("artist".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Ignr) => {
                            output_midi
                                .rmidi_info
                                .insert("genre".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Ipic) => {
                            output_midi
                                .rmidi_info
                                .insert("picture".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Icop) => {
                            output_midi
                                .rmidi_info
                                .insert("copyright".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Icmt) => {
                            output_midi
                                .rmidi_info
                                .insert("comment".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Ieng) => {
                            output_midi
                                .rmidi_info
                                .insert("engineer".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Isft) => {
                            output_midi
                                .rmidi_info
                                .insert("software".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Isbj) => {
                            output_midi
                                .rmidi_info
                                .insert("subject".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Ienc) => {
                            output_midi
                                .rmidi_info
                                .insert("infoEncoding".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Menc) => {
                            output_midi
                                .rmidi_info
                                .insert("midiEncoding".to_string(), info_data);
                        }
                        Some(RMIDInfoFourCC::Dbnk) => {
                            // Invalid offsets are treated as missing.
                            let offset = if info_data.len() == 2 {
                                Some(read_little_endian(&info_data, 2, 0))
                            } else {
                                None
                            };
                            match offset {
                                Some(o) if o <= 127 => dbnk = Some(o),
                                _ => {
                                    let shown = match offset {
                                        Some(o) => o.to_string(),
                                        None => format!("{} bytes", info_data.len()),
                                    };
                                    SpessaLog::warn(&format!(
                                        "Invalid DBNK chunk ({}), ignoring it.",
                                        shown
                                    ));
                                }
                            }
                        }
                        None => {
                            SpessaLog::warn(&format!(
                                "Unknown RMIDI Info: {}",
                                info_chunk.header
                            ));
                            // Not ported (RMIDI writer only, no effect on the MIDI-to-WAV
                            // output): outputMIDI.rmidiExtraChunks.info.push(...)
                        }
                    }
                }
            }
        }
    }

    if output_midi.embedded_sound_bank.is_none() {
        // If no embedded bank, assume 0
        output_midi.bank_offset = 0;
    } else if let Some(d) = dbnk {
        output_midi.bank_offset = d;
    } else if is_sf2_rmidi {
        // Defaults to 1 according to the spec
        output_midi.bank_offset = 1;
    } else if output_midi.is_dls_rmidi {
        // Assume bank offset of 0 by default. If we find any bank selects (in the SMF parser),
        // Then the offset is 1.
        output_midi.bank_offset = 0;
    }

    // Send the extracted SMF to the parser
    parse_smf_internal(output_midi, &mut smf_file_binary, file_name)?;

    // The DBNK chunk overrides the bank offset detected by the SMF parser
    if output_midi.embedded_sound_bank.is_some()
        && let Some(d) = dbnk
    {
        output_midi.bank_offset = d;
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Unit tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::byte_functions::big_endian::write_big_endian;
    use crate::utils::riff_chunk::RIFFChunk;

    /// Builds a minimal MThd + one empty MTrk SMF payload (used as the RMIDI "data" chunk).
    fn minimal_smf() -> Vec<u8> {
        let mut b = b"MThd".to_vec();
        b.extend(write_big_endian(6, 4));
        b.extend_from_slice(&[0x00, 0x00]); // format 0
        b.extend_from_slice(&[0x00, 0x01]); // 1 track
        b.extend_from_slice(&[0x01, 0xE0]); // division 480
        b.extend_from_slice(b"MTrk");
        b.extend(write_big_endian(4, 4));
        // delta=0, FF 2F 00 (EndOfTrack)
        b.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
        b
    }

    /// Builds a minimal well-formed RMIDI file: RIFF/RMID/data(SMF)/LIST-INFO(INAM).
    fn build_rmidi(name: Option<&str>) -> Vec<u8> {
        let smf = minimal_smf();
        let data_chunk = RIFFChunk::write("data", &smf, false, false).to_vec();

        let mut info_parts: Vec<u8> = Vec::new();
        if let Some(n) = name {
            let mut name_bytes = n.as_bytes().to_vec();
            name_bytes.push(0);
            info_parts.extend(RIFFChunk::write("INAM", &name_bytes, false, false).to_vec());
        }
        let info_refs: Vec<&[u8]> = vec![&info_parts];
        let list_info = RIFFChunk::write_parts("INFO", &info_refs, true).to_vec();

        let mut riff_body = Vec::new();
        riff_body.extend_from_slice(b"RMID");
        riff_body.extend_from_slice(&data_chunk);
        riff_body.extend_from_slice(&list_info);
        let riff_refs: Vec<&[u8]> = vec![&riff_body];
        RIFFChunk::write_parts("RIFF", &riff_refs, false).to_vec()
    }

    fn parse(data: &[u8], file_name: &str) -> Result<BasicMidi, String> {
        let mut midi = BasicMidi::new();
        // Simulate BasicMidi::from_array_buffer's peek: current_index starts at 0.
        let mut binary_data = IndexedByteArray::from_slice(data);
        parse_rmidi_internal(&mut midi, &mut binary_data, file_name)?;
        Ok(midi)
    }

    #[test]
    fn test_parse_rmidi_valid_file_ok() {
        let rmidi = build_rmidi(Some("Test Song"));
        let midi = parse(&rmidi, "test.rmi").unwrap();
        assert_eq!(midi.tracks.len(), 1);
        assert_eq!(midi.time_division, 480);
    }

    #[test]
    fn test_parse_rmidi_info_name_stored() {
        let rmidi = build_rmidi(Some("Test Song"));
        let midi = parse(&rmidi, "test.rmi").unwrap();
        let name = midi.rmidi_info.get("name").expect("name should be stored");
        assert_eq!(&name[..9], b"Test Song");
    }

    #[test]
    fn test_parse_rmidi_bank_offset_defaults_zero_without_soundbank() {
        let rmidi = build_rmidi(None);
        let midi = parse(&rmidi, "test.rmi").unwrap();
        // No embedded sound bank → bank offset forced to 0.
        assert_eq!(midi.bank_offset, 0);
        assert!(midi.embedded_sound_bank.is_none());
    }

    #[test]
    fn test_parse_rmidi_bad_rmid_header_returns_err() {
        // "RIFF" + size + "BADX" instead of "RMID"
        let mut data = b"RIFF".to_vec();
        data.extend(write_big_endian(4, 4));
        data.extend_from_slice(b"BADX");
        let result = parse(&data, "bad.rmi");
        assert!(result.is_err());
        assert!(result.err().unwrap().contains("RMID"));
    }

    #[test]
    fn test_parse_rmidi_bad_data_chunk_header_returns_err() {
        // "RIFF" + size + "RMID" + a wrong first sub-chunk header "JUNK"
        let mut data = b"RIFF".to_vec();
        data.extend(write_big_endian(100, 4));
        data.extend_from_slice(b"RMID");
        data.extend_from_slice(b"JUNK");
        data.extend(write_big_endian(0, 4));
        let result = parse(&data, "bad.rmi");
        assert!(result.is_err());
        assert!(result.err().unwrap().contains("data"));
    }

    #[test]
    fn test_parse_rmidi_calls_through_to_smf_parser() {
        // Verify the extracted SMF actually gets parsed (flush() ran, tracks populated).
        let rmidi = build_rmidi(Some("Song"));
        let midi = parse(&rmidi, "test.rmi").unwrap();
        assert_eq!(midi.format, crate::midi::types::MidiFormat::SingleTrack);
    }

    #[test]
    fn test_parse_rmidi_file_name_passed_through() {
        let rmidi = build_rmidi(None);
        let midi = parse(&rmidi, "myfile.rmi").unwrap();
        // Since there's no track name and no rmidi INAM, file_name becomes the fallback name
        // source used elsewhere; here we simply verify it was accepted without error and the
        // MIDI parsed. (file_name itself is not stored on BasicMidi directly by parseSMFInternal
        // unless binaryName is empty — this just exercises the parameter plumbing.)
        assert_eq!(midi.tracks.len(), 1);
    }
}
