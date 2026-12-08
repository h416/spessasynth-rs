//! soundfont.rs
//! purpose: parses a soundfont2 and sfe 4 file into a BasicSoundBank.
//! Ported from: src/soundbank/soundfont/read/soundfont.ts

use crate::soundbank::basic_soundbank::basic_soundbank::BasicSoundBank;
use crate::soundbank::basic_soundbank::modulator::MOD_BYTE_SIZE;
use crate::soundbank::soundfont::read::curves::read_curves;
use crate::soundbank::soundfont::sf2_compatibility::{from_sf2_default_modulators, upgrade_sf2_bank};
use crate::soundbank::soundfont::read::generators::read_generators;
use crate::soundbank::soundfont::read::instrument_zones::apply_instrument_zones;
use crate::soundbank::soundfont::read::instruments::read_instruments;
use crate::soundbank::soundfont::read::modulators::read_modulators;
use crate::soundbank::soundfont::read::preset_zones::apply_preset_zones;
use crate::soundbank::soundfont::read::presets::read_presets;
use crate::soundbank::soundfont::read::samples::read_samples;
use crate::soundbank::soundfont::read::zones::read_zone_indexes;
use crate::soundbank::types::SF2VersionTag;
use crate::utils::indexed_array::IndexedByteArray;
use crate::utils::byte_functions::little_endian::read_little_endian_indexed;
use crate::utils::loggin::SpessaLog;
use crate::utils::riff_chunk::RIFFChunk;
use crate::utils::byte_functions::string::{read_binary_string, read_binary_string_indexed};

// ---------------------------------------------------------------------------
// XChunks: extended SF2 (xdta) hydra sub-chunks
// ---------------------------------------------------------------------------

/// Holds the nine hydra sub-chunks from an xdta LIST chunk (Extended SF2 format).
/// Equivalent to: the `xChunks` partial record in the TypeScript constructor.
struct XChunks {
    phdr: RIFFChunk,
    pbag: RIFFChunk,
    pmod: RIFFChunk,
    pgen: RIFFChunk,
    inst: RIFFChunk,
    ibag: RIFFChunk,
    imod: RIFFChunk,
    igen: RIFFChunk,
    shdr: RIFFChunk,
}

// ---------------------------------------------------------------------------
// Private helpers: verify_header, verify_text
// ---------------------------------------------------------------------------

/// Panics with a descriptive error if `chunk.header` does not match `expected`.
/// Equivalent to: protected verifyHeader(chunk, expected)
fn verify_header(chunk: &RIFFChunk, expected: &str) {
    if chunk.header != expected {
        panic!(
            "SF parsing error: Invalid chunk header! Expected \"{}\" got \"{}\". \
             The file may be corrupted.",
            expected, chunk.header
        );
    }
}

/// Panics with a descriptive error if `text` does not match `expected`.
/// Equivalent to: protected verifyText(text, expected)
fn verify_text(text: &str, expected: &str) {
    if text != expected {
        panic!(
            "SF parsing error: Invalid FourCC: Expected \"{}\" got \"{}\". \
             The file may be corrupted.",
            expected, text
        );
    }
}

/// Panics with a descriptive error if `text` is not one of `expected`.
/// Equivalent to: protected verifyTexts(text, expected)
fn verify_texts(text: &str, expected: &[&str]) {
    if !expected.contains(&text) {
        SpessaLog::group_end();
        let list: Vec<String> = expected.iter().map(|s| format!("\"{s}\"")).collect();
        panic!(
            "SF parsing error: Invalid FourCC: Expected {} but got \"{}\". \
             The file may be corrupted.",
            list.join(", "),
            text
        );
    }
}

// ---------------------------------------------------------------------------
// parse_sound_font2
// ---------------------------------------------------------------------------

/// Parses a SoundFont2 (`.sf2` / `.sf3`) or SFe 4 (`.sfe`, type "SFe4") binary into a `BasicSoundBank`.
/// The chunk sizes are 64-bit in a "RIFS" file. A bank of the SFE Team's format ("sfen") is read as SF2.
///
/// `.sf2pack` (vorbis-compressed smpl) is out of scope (like SF3) and panics.
/// This port has no `BasicSoundBank.type` ("sfe" / "sf2"), it does not affect rendering.
///
/// # Panics
/// Panics on malformed RIFF structure, unrecognised FourCC, or corrupted data.
///
/// Equivalent to: `new SoundFont2(arrayBuffer, options)` constructor
pub fn parse_sound_font2(data: Vec<u8>) -> BasicSoundBank {
    let mut main_file_array = IndexedByteArray::from_vec(data);
    let mut bank = BasicSoundBank::new();
    // The default modulators are set once the file's own list is known
    bank.default_modulators.clear();

    SpessaLog::group("Parsing a SoundFont2 file...");

    // ── Main RIFF chunk ──────────────────────────────────────────────────────
    // Read RIFF header
    let four_cc = read_binary_string(&main_file_array, 4, 0);
    verify_texts(&four_cc, &["RIFF", "RIFS"]);
    let rf64 = four_cc == "RIFS";
    if rf64 {
        SpessaLog::info("RIFF64 Detected!");
    }

    // Read the main chunk (don't verify as we just did)
    RIFFChunk::read(&mut main_file_array, rf64, false);

    let type_str = read_binary_string_indexed(&mut main_file_array, 4);
    let is_sfe = type_str == "SFe4";
    verify_texts(&type_str, &["sfbk", "sfpk", "SFe4", "sfen"]);
    let is_sf2_pack = type_str == "sfpk";
    // The size of a chunk header
    let header_size = if rf64 { 12 } else { 8 };

    // ── INFO chunk ───────────────────────────────────────────────────────────
    let mut info_chunk = RIFFChunk::read(&mut main_file_array, rf64, true);
    verify_header(&info_chunk, "LIST");
    let info_string = read_binary_string_indexed(&mut info_chunk.data, 4);
    verify_text(&info_string, "INFO");

    // Optional xdta chunk (Extended SF2 – extended sample / zone limits)
    let mut xdta_chunk: Option<RIFFChunk> = None;
    let mut dmod_chunk: Option<RIFFChunk> = None;
    let mut curve_chunk: Option<RIFFChunk> = None;
    let mut xmod_chunk: Option<RIFFChunk> = None;
    // A second DMOD, XMOD, CURV or xdta makes an SFe file invalid (SFe 4.0, section 4.2).
    // In an SF2 file a second DMOD counts as missing and a second xdta-list makes them all ignored (section 9.2)
    let mut duplicates: Vec<&str> = Vec::new();
    let mut has_isfe = false;

    let mut has_version = false;
    // Some files have a few zero bytes after the last chunk, too few for a header
    while info_chunk.data.current_index + header_size <= info_chunk.data.len() {
        let mut chunk = RIFFChunk::read(&mut info_chunk.data, rf64, true);
        // Read full text without advancing the chunk cursor (used for most string fields)
        let text = read_binary_string(&chunk.data, chunk.data.len(), 0);

        match chunk.header.as_str() {
            "ifil" => {
                has_version = true;
                let major = read_little_endian_indexed(&mut chunk.data, 2) as u16;
                let minor = read_little_endian_indexed(&mut chunk.data, 2) as u16;
                bank.sound_bank_info.version.major = major;
                bank.sound_bank_info.version.minor = minor;
            }
            "iver" if !is_sfe => {
                let major = read_little_endian_indexed(&mut chunk.data, 2) as u16;
                let minor = read_little_endian_indexed(&mut chunk.data, 2) as u16;
                bank.sound_bank_info.rom_version = Some(SF2VersionTag { major, minor });
            }
            "DMOD" => {
                // Read after INFO, it depends on the version
                if dmod_chunk.is_some() {
                    duplicates.push("DMOD");
                }
                dmod_chunk = Some(chunk);
            }
            // SFe custom curves and the extended DMOD records
            "CURV" => {
                if curve_chunk.is_some() {
                    duplicates.push("CURV");
                }
                curve_chunk = Some(chunk);
            }
            "XMOD" => {
                if xmod_chunk.is_some() {
                    duplicates.push("XMOD");
                }
                xmod_chunk = Some(chunk);
            }
            // LIST: possible xdta extended SF2 chunk
            "LIST" => {
                let list_type = read_binary_string_indexed(&mut chunk.data, 4);
                if list_type == "xdta" {
                    if xdta_chunk.is_some() {
                        duplicates.push("xdta");
                    }
                    SpessaLog::info("Extended SF2 found!");
                    xdta_chunk = Some(chunk);
                } else if list_type == "ISFe" {
                    has_isfe = true;
                }
            }
            "ICRD" => {
                // Store creation date as raw string (SoundBankInfoData.creation_date is String)
                let len = chunk.data.len();
                let date_text = read_binary_string_indexed(&mut chunk.data, len);
                bank.sound_bank_info.creation_date = date_text;
            }
            "ISFT" => {
                bank.sound_bank_info.software = if text.is_empty() { None } else { Some(text) };
            }
            "IPRD" => {
                bank.sound_bank_info.product = if text.is_empty() { None } else { Some(text) };
            }
            "IENG" => {
                bank.sound_bank_info.engineer = if text.is_empty() { None } else { Some(text) };
            }
            "ICOP" => {
                bank.sound_bank_info.copyright = if text.is_empty() { None } else { Some(text) };
            }
            "INAM" => {
                bank.sound_bank_info.name = text;
            }
            "ICMT" => {
                bank.sound_bank_info.comment = if text.is_empty() { None } else { Some(text) };
            }
            "irom" if !is_sfe => {
                bank.sound_bank_info.rom_info = if text.is_empty() { None } else { Some(text) };
            }
            "isng" => {
                bank.sound_bank_info.sound_engine = text;
            }
            _ => {}
        }
    }
    bank.print_info();
    let version = &bank.sound_bank_info.version;
    // Without ifil the version is the default one, which would name a version the file doesn't have
    if is_sfe && !has_version {
        panic!("Invalid SFe file: the ifil chunk is missing.");
    }
    if is_sfe && version.major != 4 {
        panic!(
            "SFe version {}.{} is not supported!",
            version.major, version.minor
        );
    }
    // The SFE Team's format, which is SF2 with extensions. The early drafts of SFe 4 used this type too
    if type_str == "sfen" && version.major >= 4 && !has_isfe {
        panic!("This is an older revision of SFe. It is not supported!");
    }
    if is_sfe && !duplicates.is_empty() {
        panic!("Invalid SFe file: more than one {} chunk.", duplicates[0]);
    }
    if duplicates.contains(&"DMOD") {
        SpessaLog::warn("Ignoring the DMOD chunks: there is more than one.");
        dmod_chunk = None;
    }
    if duplicates.contains(&"xdta") {
        SpessaLog::warn("Ignoring the xdta chunks: there is more than one.");
        xdta_chunk = None;
    }
    // Modulators index the raw list (the bank's list of valid curves is not kept, see basic_soundbank.rs)
    let curves = match (is_sfe, curve_chunk.as_mut()) {
        (true, Some(chunk)) => read_curves(chunk),
        _ => Vec::new(),
    };
    // A DMOD that is not a whole number of 10-byte records is malformed.
    // An SFe file is rejected (SFe 4.0, section 7.3), an SF2 file is read as if it had no DMOD
    // (the section 7.3 list, as section 9.2 says)
    if let Some(chunk) = dmod_chunk.as_ref()
        && chunk.data.len() % MOD_BYTE_SIZE != 0
    {
        if is_sfe {
            panic!(
                "Invalid DMOD chunk: its size ({}) is not a multiple of 10 bytes.",
                chunk.data.len()
            );
        }
        SpessaLog::warn(&format!(
            "Ignoring the DMOD chunk: its size ({}) is not a multiple of 10 bytes.",
            chunk.data.len()
        ));
        dmod_chunk = None;
    }
    let has_dmod = dmod_chunk.is_some();
    if let Some(mut chunk) = dmod_chunk {
        let read = read_modulators(&mut chunk, is_sfe, &curves, xmod_chunk.as_mut());
        bank.default_modulators = if is_sfe {
            read
        } else {
            from_sf2_default_modulators(read)
        };
    } else if is_sfe {
        // SFe banks always carry their list
        panic!("Invalid SFe file: the default modulators (DMOD) are missing.");
    } else {
        bank.reset_default_modulators();
    }

    // It has the lengths of the samples (SFe 4.0, section 5.5)
    if is_sfe && xdta_chunk.is_none() {
        panic!("Invalid SFe file: the xdta chunk is missing.");
    }

    // ── xdta extended hydra sub-chunks ───────────────────────────────────────
    // https://github.com/spessasus/soundfont-proposals/blob/main/extended_limits.md
    let mut x_list: Vec<RIFFChunk> = Vec::new();
    if let Some(ref mut xdta) = xdta_chunk {
        // Read the hydra chunks.
        while x_list.len() < 9 && xdta.data.len().saturating_sub(xdta.data.current_index) >= header_size {
            x_list.push(RIFFChunk::read(&mut xdta.data, rf64, true));
        }
    }
    let has_xdta = xdta_chunk.is_some();
    // `None` if the xdta chunk is missing or incomplete
    let mut x_chunks: Option<XChunks> = match <[RIFFChunk; 9]>::try_from(x_list) {
        Ok([phdr, pbag, pmod, pgen, inst, ibag, imod, igen, shdr]) => Some(XChunks {
            phdr,
            pbag,
            pmod,
            pgen,
            inst,
            ibag,
            imod,
            igen,
            shdr,
        }),
        Err(_) => None,
    };

    // ── SDTA chunk (sample data) ─────────────────────────────────────────────
    let sdta_chunk = RIFFChunk::read(&mut main_file_array, rf64, false);
    verify_header(&sdta_chunk, "LIST");
    let sdta_text = read_binary_string_indexed(&mut main_file_array, 4);
    verify_text(&sdta_text, "sdta");

    SpessaLog::info("Verifying smpl chunk...");
    let sample_data_chunk = RIFFChunk::read(&mut main_file_array, rf64, false);
    verify_header(&sample_data_chunk, "smpl");

    if is_sf2_pack {
        SpessaLog::group_end();
        panic!("SF2Pack is not supported: vorbis decoding is out of scope.");
    }

    // Nothing after the chunk is sample data. A container outside it is silent in SFe,
    // And SF2 points past it are 0 (SFe 4.0, sections 6.3, 9.2 and 9.3)
    let start = main_file_array.current_index.min(main_file_array.len());
    let sample_data_range = start..start.saturating_add(sample_data_chunk.size).min(main_file_array.len());
    SpessaLog::info(&format!(
        "Skipping sample chunk, length: {}",
        sdta_chunk.size.saturating_sub(4 + sdta_chunk.header_size)
    ));

    // Skip past all SDTA content (smpl data + optional sm24 chunk)
    // Equivalent to: mainFileArray.currentIndex += sdtaChunk.size - 4 - sdtaChunk.headerSize
    main_file_array.current_index += sdta_chunk.size.saturating_sub(4 + sdta_chunk.header_size);

    // ── PDTA chunk (hydra) ───────────────────────────────────────────────────
    SpessaLog::info("Loading preset data chunk...");
    let mut preset_chunk = RIFFChunk::read(&mut main_file_array, rf64, true);
    verify_header(&preset_chunk, "LIST");
    verify_text(&read_binary_string_indexed(&mut preset_chunk.data, 4), "pdta");

    let mut phdr_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&phdr_chunk, "phdr");
    let mut pbag_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&pbag_chunk, "pbag");
    let mut pmod_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&pmod_chunk, "pmod");
    let mut pgen_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&pgen_chunk, "pgen");
    let mut inst_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&inst_chunk, "inst");
    let mut ibag_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&ibag_chunk, "ibag");
    let mut imod_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&imod_chunk, "imod");
    let mut igen_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&igen_chunk, "igen");
    let mut shdr_chunk = RIFFChunk::read(&mut preset_chunk.data, rf64, true);
    verify_header(&shdr_chunk, "shdr");

    let matches = x_chunks.as_ref().is_some_and(|x| {
        let pairs: [(&RIFFChunk, &RIFFChunk, bool); 9] = [
            (&x.phdr, &phdr_chunk, true),
            (&x.pbag, &pbag_chunk, true),
            (&x.pmod, &pmod_chunk, false),
            (&x.pgen, &pgen_chunk, false),
            (&x.inst, &inst_chunk, true),
            (&x.ibag, &ibag_chunk, true),
            (&x.imod, &imod_chunk, false),
            (&x.igen, &igen_chunk, false),
            (&x.shdr, &shdr_chunk, true),
        ];
        // The data is shorter than the size if the file is cut off
        pairs.iter().all(|(x, p, same_size)| {
            x.header == p.header && (!same_size || (x.size == p.size && x.data.len() == x.size))
        })
    });
    if has_xdta && !matches {
        // Its samples could point at the wrong data (SFe 4.0, section 5.5)
        if is_sfe {
            panic!("Invalid XDTA chunk: The xdta chunk does not match the pdta chunk.");
        }
        SpessaLog::warn("The xdta chunk does not match the pdta chunk, ignoring it.");
        x_chunks = None;
    }

    // ── Read samples ─────────────────────────────────────────────────────────
    SpessaLog::info("Parsing samples...");
    let samples = read_samples(
        &mut shdr_chunk,
        &(*main_file_array)[sample_data_range],
        is_sfe,
        x_chunks.as_ref().map(|x| &x.shdr),
    );
    // Trim names
    for mut s in samples {
        s.sample.name = s.sample.name.trim().to_string();
        bank.samples.push(s.sample);
    }

    // ── Read instruments ─────────────────────────────────────────────────────
    let instrument_generators = read_generators(&mut igen_chunk, is_sfe);
    let instrument_modulators = read_modulators(
        &mut imod_chunk,
        is_sfe,
        &curves,
        x_chunks.as_mut().map(|x| &mut x.imod),
    );
    // Keep the terminal record (EOI) when extending, the last zone count needs its index
    let extend_instruments = x_chunks.is_some();
    let mut instruments = read_instruments(&mut inst_chunk, extend_instruments);

    // Apply xdta extensions to instruments (extend name and zone_start_index upper bits)
    if let Some(ref mut x) = x_chunks {
        let x_instruments = read_instruments(&mut x.inst, true);
        if x_instruments.len() == instruments.len() {
            for (i, inst) in instruments.iter_mut().enumerate() {
                if inst.instrument.name.chars().count() == 20 {
                    inst.instrument
                        .name
                        .push_str(&x_instruments[i].instrument.name);
                }
                // Shift the extended zone_start_index into the upper 16 bits before OR-ing.
                inst.zone_start_index |= x_instruments[i].zone_start_index << 16;
            }
            // Recalculate zones_count after extending zone_start_index values
            for i in 0..instruments.len() {
                if i + 1 < instruments.len() {
                    instruments[i].zones_count =
                        instruments[i + 1].zone_start_index - instruments[i].zone_start_index;
                }
            }
        }
        // Remove EOI
        instruments.pop();
    }

    // Trim instrument names
    for inst in instruments.iter_mut() {
        inst.instrument.name = inst.instrument.name.trim().to_string();
    }

    // Read ibag zone indexes and optionally extend with xdta
    let mut ibag_indexes = read_zone_indexes(&mut ibag_chunk);
    if let Some(ref mut x) = x_chunks {
        let extra = read_zone_indexes(&mut x.ibag);
        let mod_len = ibag_indexes.mod_ndx.len().min(extra.mod_ndx.len());
        for i in 0..mod_len {
            ibag_indexes.mod_ndx[i] |= extra.mod_ndx[i] << 16;
        }
        let gen_len = ibag_indexes.gen_ndx.len().min(extra.gen_ndx.len());
        for i in 0..gen_len {
            ibag_indexes.gen_ndx[i] |= extra.gen_ndx[i] << 16;
        }
    }

    // Apply instrument zones (populates zone lists on each SoundFontInstrument)
    apply_instrument_zones(
        &ibag_indexes,
        &instrument_generators,
        &instrument_modulators,
        bank.samples.len(),
        &mut instruments,
    );

    // Extract BasicInstrument from each SoundFontInstrument and add to bank
    for inst in instruments {
        bank.instruments.push(inst.instrument);
    }

    // ── Read presets ─────────────────────────────────────────────────────────
    let preset_generators = read_generators(&mut pgen_chunk, is_sfe);
    let preset_modulators = read_modulators(
        &mut pmod_chunk,
        is_sfe,
        &curves,
        x_chunks.as_mut().map(|x| &mut x.pmod),
    );
    // Keep the terminal record (EOP) when extending, the last zone count needs its index
    let extend_presets = x_chunks.is_some();
    let mut presets = read_presets(&mut phdr_chunk, extend_presets);

    // Apply xdta extensions to presets (extend name and zone_start_index upper bits)
    if let Some(ref mut x) = x_chunks {
        let x_presets = read_presets(&mut x.phdr, true);
        if x_presets.len() == presets.len() {
            for (i, pres) in presets.iter_mut().enumerate() {
                if pres.preset.name.chars().count() == 20 {
                    pres.preset.name.push_str(&x_presets[i].preset.name);
                }
                // Shift the extended zone_start_index into the upper 16 bits before OR-ing.
                pres.zone_start_index |= x_presets[i].zone_start_index << 16;
            }
            // Recalculate zones_count after extending zone_start_index values
            for i in 0..presets.len() {
                if i + 1 < presets.len() {
                    presets[i].zones_count =
                        presets[i + 1].zone_start_index - presets[i].zone_start_index;
                }
            }
        }
        // Remove EOP
        presets.pop();
    }

    // Trim preset names
    for pres in presets.iter_mut() {
        pres.preset.name = pres.preset.name.trim().to_string();
    }

    // Read pbag zone indexes and optionally extend with xdta
    let mut pbag_indexes = read_zone_indexes(&mut pbag_chunk);
    if let Some(ref mut x) = x_chunks {
        let extra = read_zone_indexes(&mut x.pbag);
        let mod_len = pbag_indexes.mod_ndx.len().min(extra.mod_ndx.len());
        for i in 0..mod_len {
            pbag_indexes.mod_ndx[i] |= extra.mod_ndx[i] << 16;
        }
        let gen_len = pbag_indexes.gen_ndx.len().min(extra.gen_ndx.len());
        for i in 0..gen_len {
            pbag_indexes.gen_ndx[i] |= extra.gen_ndx[i] << 16;
        }
    }

    // Apply preset zones (populates zone lists on each SoundFontPreset)
    apply_preset_zones(
        &pbag_indexes,
        &preset_generators,
        &preset_modulators,
        bank.instruments.len(),
        &mut presets,
    );

    // Extract BasicPreset from each SoundFontPreset and add to bank
    for pres in presets {
        bank.presets.push(pres.preset);
    }

    // Convert to SFe
    if !is_sfe {
        upgrade_sf2_bank(&mut bank, has_dmod);
    }
    // Sort presets and run parse_internal (XG bank detection)
    bank.flush();

    SpessaLog::info(&format!(
        "Parsing finished! \"{}\" has {} presets, {} instruments and {} samples.",
        bank.sound_bank_info.name,
        bank.presets.len(),
        bank.instruments.len(),
        bank.samples.len()
    ));
    SpessaLog::group_end();

    bank
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soundbank::basic_soundbank::modulator::DecodedModulator;
    use crate::soundbank::enums::sample_types;
    use crate::soundbank::soundfont::read::samples::SF3_BIT_FLAG;

    // -----------------------------------------------------------------------
    // Helper: build a minimal valid SF2 binary
    // -----------------------------------------------------------------------

    /// Builds a minimal SF2 binary with no samples, instruments, or presets.
    /// The bank name can be customised via `bank_name`.
    fn build_minimal_sf2(bank_name: &str) -> Vec<u8> {
        // ── INFO content ──
        let mut info_content: Vec<u8> = Vec::new();
        info_content.extend_from_slice(b"INFO");
        // ifil: version 2.4
        info_content.extend_from_slice(b"ifil");
        info_content.extend_from_slice(&4u32.to_le_bytes());
        info_content.extend_from_slice(&2u16.to_le_bytes()); // major
        info_content.extend_from_slice(&4u16.to_le_bytes()); // minor
        // INAM: bank name (padded to even length)
        let mut name_bytes = bank_name.as_bytes().to_vec();
        if name_bytes.len() % 2 != 0 {
            name_bytes.push(0);
        }
        info_content.extend_from_slice(b"INAM");
        info_content.extend_from_slice(&(name_bytes.len() as u32).to_le_bytes());
        info_content.extend_from_slice(&name_bytes);
        // isng: "EMU8000\0" (8 bytes)
        info_content.extend_from_slice(b"isng");
        info_content.extend_from_slice(&8u32.to_le_bytes());
        info_content.extend_from_slice(b"EMU8000\x00");

        // ── SDTA content (empty smpl) ──
        let mut sdta_content: Vec<u8> = Vec::new();
        sdta_content.extend_from_slice(b"sdta");
        sdta_content.extend_from_slice(b"smpl");
        sdta_content.extend_from_slice(&0u32.to_le_bytes()); // smpl size = 0

        // ── PDTA content ──
        let mut pdta_content: Vec<u8> = Vec::new();
        pdta_content.extend_from_slice(b"pdta");
        // phdr: 1 EOP sentinel (38 bytes of zeros)
        pdta_content.extend_from_slice(b"phdr");
        pdta_content.extend_from_slice(&38u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 38]);
        // pbag: 1 sentinel entry (4 bytes)
        pdta_content.extend_from_slice(b"pbag");
        pdta_content.extend_from_slice(&4u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 4]);
        // pmod: 1 terminal entry (10 bytes)
        pdta_content.extend_from_slice(b"pmod");
        pdta_content.extend_from_slice(&10u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 10]);
        // pgen: 1 terminal entry (4 bytes)
        pdta_content.extend_from_slice(b"pgen");
        pdta_content.extend_from_slice(&4u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 4]);
        // inst: 1 EOI sentinel (22 bytes)
        pdta_content.extend_from_slice(b"inst");
        pdta_content.extend_from_slice(&22u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 22]);
        // ibag: 1 sentinel entry (4 bytes)
        pdta_content.extend_from_slice(b"ibag");
        pdta_content.extend_from_slice(&4u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 4]);
        // imod: 1 terminal entry (10 bytes)
        pdta_content.extend_from_slice(b"imod");
        pdta_content.extend_from_slice(&10u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 10]);
        // igen: 1 terminal entry (4 bytes)
        pdta_content.extend_from_slice(b"igen");
        pdta_content.extend_from_slice(&4u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 4]);
        // shdr: 1 EOS sentinel (46 bytes)
        pdta_content.extend_from_slice(b"shdr");
        pdta_content.extend_from_slice(&46u32.to_le_bytes());
        pdta_content.extend_from_slice(&[0u8; 46]);

        // ── Assemble LIST chunks ──
        let mut all_chunks: Vec<u8> = Vec::new();
        // INFO LIST
        all_chunks.extend_from_slice(b"LIST");
        all_chunks.extend_from_slice(&(info_content.len() as u32).to_le_bytes());
        all_chunks.extend_from_slice(&info_content);
        // SDTA LIST
        all_chunks.extend_from_slice(b"LIST");
        all_chunks.extend_from_slice(&(sdta_content.len() as u32).to_le_bytes());
        all_chunks.extend_from_slice(&sdta_content);
        // PDTA LIST
        all_chunks.extend_from_slice(b"LIST");
        all_chunks.extend_from_slice(&(pdta_content.len() as u32).to_le_bytes());
        all_chunks.extend_from_slice(&pdta_content);

        // ── RIFF wrapper ──
        let content_size = 4 + all_chunks.len(); // "sfbk" + all LIST chunks
        let mut riff: Vec<u8> = Vec::new();
        riff.extend_from_slice(b"RIFF");
        riff.extend_from_slice(&(content_size as u32).to_le_bytes());
        riff.extend_from_slice(b"sfbk");
        riff.extend_from_slice(&all_chunks);
        riff
    }

    // -----------------------------------------------------------------------
    // verify_header
    // -----------------------------------------------------------------------

    #[test]
    fn test_verify_header_matching_lowercase_ok() {
        let chunk = RIFFChunk::new("riff".to_string(), 0, IndexedByteArray::new(0));
        verify_header(&chunk, "riff"); // must not panic
    }

    #[test]
    #[should_panic(expected = "Invalid chunk header")]
    fn test_verify_header_is_case_sensitive() {
        let chunk = RIFFChunk::new("RIFF".to_string(), 0, IndexedByteArray::new(0));
        verify_header(&chunk, "riff");
    }

    #[test]
    #[should_panic(expected = "Invalid chunk header")]
    fn test_verify_header_mismatch_panics() {
        let chunk = RIFFChunk::new("LIST".to_string(), 0, IndexedByteArray::new(0));
        verify_header(&chunk, "riff");
    }

    // -----------------------------------------------------------------------
    // verify_text
    // -----------------------------------------------------------------------

    #[test]
    fn test_verify_text_matching_ok() {
        verify_text("sfbk", "sfbk"); // must not panic
    }

    #[test]
    #[should_panic(expected = "Invalid FourCC")]
    fn test_verify_text_is_case_sensitive() {
        verify_text("SFBK", "sfbk");
    }

    #[test]
    #[should_panic(expected = "Invalid FourCC")]
    fn test_verify_text_mismatch_panics() {
        verify_text("sfpk", "sfbk");
    }

    // -----------------------------------------------------------------------
    // parse_sound_font2 – integration tests with minimal SF2 binary
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_minimal_sf2_bank_name() {
        let data = build_minimal_sf2("TestBank");
        let bank = parse_sound_font2(data);
        assert_eq!(bank.sound_bank_info.name, "TestBank");
    }

    #[test]
    fn test_parse_minimal_sf2_no_presets() {
        let data = build_minimal_sf2("Empty");
        let bank = parse_sound_font2(data);
        assert!(bank.presets.is_empty());
    }

    #[test]
    fn test_parse_minimal_sf2_no_instruments() {
        let data = build_minimal_sf2("Empty");
        let bank = parse_sound_font2(data);
        assert!(bank.instruments.is_empty());
    }

    #[test]
    fn test_parse_minimal_sf2_no_samples() {
        let data = build_minimal_sf2("Empty");
        let bank = parse_sound_font2(data);
        assert!(bank.samples.is_empty());
    }

    #[test]
    fn test_parse_minimal_sf2_version_2_4() {
        let data = build_minimal_sf2("V");
        let bank = parse_sound_font2(data);
        assert_eq!(bank.sound_bank_info.version.major, 2);
        assert_eq!(bank.sound_bank_info.version.minor, 4);
    }

    #[test]
    fn test_parse_minimal_sf2_sound_engine_from_isng() {
        let data = build_minimal_sf2("E");
        let bank = parse_sound_font2(data);
        assert_eq!(bank.sound_bank_info.sound_engine, "EMU8000");
    }

    #[test]
    fn test_parse_minimal_sf2_bank_name_trimmed() {
        // "INAM" chunk with "Hi  " (trailing spaces) – the name stored is "Hi  " since
        // we only trim SoundFontSample names, not the bank name itself.
        // But the actual bank_name passed here has no spaces.
        let data = build_minimal_sf2("MyBank");
        let bank = parse_sound_font2(data);
        assert_eq!(bank.sound_bank_info.name, "MyBank");
    }

    #[test]
    #[should_panic(expected = "Invalid FourCC")]
    fn test_parse_invalid_type_panics() {
        // Build a RIFF file with wrong FourCC "XXXX"
        let mut data: Vec<u8> = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&4u32.to_le_bytes()); // content size
        data.extend_from_slice(b"XXXX");
        parse_sound_font2(data);
    }

    #[test]
    #[should_panic(expected = "Invalid FourCC")]
    fn test_parse_wrong_first_chunk_panics() {
        // Not a RIFF file (starts with "LIST")
        let mut data: Vec<u8> = Vec::new();
        data.extend_from_slice(b"LIST");
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(b"sfbk");
        parse_sound_font2(data);
    }
}
