//! pcm.rs
//! purpose: converts between the sample formats of WAV files and 32-bit floats
//! Ported from: src/utils/audio_files/pcm.ts
//!
//! Not ported: `getWriteFormat` and writing anything but 16-bit points (`encodePCM`).

/// The formats of sample points that can be decoded.
/// Equivalent to: WaveFormat
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveFormat {
    U8,
    S16le,
    S24le,
    S32le,
    F32le,
    F64le,
    Alaw,
}

impl WaveFormat {
    /// In the order of the keys of FORMAT_TAGS in wav.ts.
    pub const ALL: [WaveFormat; 7] = [
        WaveFormat::U8,
        WaveFormat::S16le,
        WaveFormat::S24le,
        WaveFormat::S32le,
        WaveFormat::F32le,
        WaveFormat::F64le,
        WaveFormat::Alaw,
    ];

    /// The size of one sample point, in bytes.
    /// Equivalent to: BYTES_PER_POINT
    pub fn bytes_per_point(self) -> usize {
        match self {
            WaveFormat::U8 => 1,
            WaveFormat::S16le => 2,
            WaveFormat::S24le => 3,
            WaveFormat::S32le => 4,
            WaveFormat::F32le => 4,
            WaveFormat::F64le => 8,
            WaveFormat::Alaw => 1,
        }
    }
}

/// Decodes the sample points of one channel to 32-bit floats. An incomplete last point is ignored.
/// Equivalent to: decodePCM(data, format, channels)
pub fn decode_pcm(data: &[u8], format: WaveFormat) -> Vec<f32> {
    let points = data.chunks_exact(format.bytes_per_point());
    // NaN and infinity become 0. A 64-bit value that is too large for 32 bits becomes infinity, so it counts as 0 too
    let zero_non_finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    match format {
        WaveFormat::U8 => points
            .map(|p| ((p[0] as f64 - 128.0) / 128.0) as f32)
            .collect(),
        WaveFormat::S16le => points
            .map(|p| (i16::from_le_bytes([p[0], p[1]]) as f64 / 32_768.0) as f32)
            .collect(),
        // Shifted up by 8 bits to get the sign
        WaveFormat::S24le => points
            .map(|p| (i32::from_le_bytes([0, p[0], p[1], p[2]]) as f64 / 2_147_483_648.0) as f32)
            .collect(),
        WaveFormat::S32le => points
            .map(|p| (i32::from_le_bytes(p.try_into().unwrap()) as f64 / 2_147_483_648.0) as f32)
            .collect(),
        WaveFormat::F32le => points
            .map(|p| zero_non_finite(f32::from_le_bytes(p.try_into().unwrap())))
            .collect(),
        WaveFormat::F64le => points
            .map(|p| zero_non_finite(f64::from_le_bytes(p.try_into().unwrap()) as f32))
            .collect(),
        WaveFormat::Alaw => points
            .map(|p| {
                // https://en.wikipedia.org/wiki/G.711#A-law
                // Every other bit is flipped, and the highest one is the sign
                let value = ((p[0] ^ 0x55) & 0x7f) as i32;
                let exponent = value >> 4;
                let mut mantissa = ((value & 0xf) << 4) + 8;
                // An exponent above 0 adds a leading 1
                if exponent > 0 {
                    mantissa = (mantissa + 256) << (exponent - 1);
                }
                let signed = if p[0] > 127 { mantissa } else { -mantissa };
                (signed as f64 / 32_768.0) as f32
            })
            .collect(),
    }
}

/// Encodes 32-bit floats to interleaved 16-bit points. Values that don't fit are limited.
///
/// Returns the number of limited values (Rust only, the example reports them).
///
/// Equivalent to: encodePCM(audioData, "s16le", output, gain)
pub fn encode_pcm_s16le(audio_data: &[Vec<f32>], output: &mut [u8], gain: f64) -> usize {
    let step = audio_data.len() * 2;
    let length = audio_data[0].len();
    let scale = gain * 32_768.0;
    let mut limited = 0;
    for (c, channel) in audio_data.iter().enumerate() {
        // The first channel sets the length
        for (i, &point) in channel.iter().take(length).enumerate() {
            let value = (point as f64 * scale + 0.5).floor();
            if !(-32_768.0..=32_767.0).contains(&value) {
                limited += 1;
            }
            // The cast limits the value, and NaN is silence
            let b = c * 2 + i * step;
            output[b..b + 2].copy_from_slice(&(value as i16).to_le_bytes());
        }
    }
    limited
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_integers() {
        assert_eq!(decode_pcm(&[0, 128, 255], WaveFormat::U8), [-1.0, 0.0, 127.0 / 128.0]);
        // An incomplete last point is ignored
        assert_eq!(decode_pcm(&[0, 0x80, 0, 0x40, 1], WaveFormat::S16le), [-1.0, 0.5]);
        assert_eq!(decode_pcm(&[0, 0, 0x80, 0, 0, 0x40], WaveFormat::S24le), [-1.0, 0.5]);
        assert_eq!(decode_pcm(&[0, 0, 0, 0xc0], WaveFormat::S32le), [-0.5]);
    }

    #[test]
    fn test_decode_floats_zeroes_non_finite() {
        let mut f32s = 0.25f32.to_le_bytes().to_vec();
        f32s.extend(f32::NAN.to_le_bytes());
        assert_eq!(decode_pcm(&f32s, WaveFormat::F32le), [0.25, 0.0]);
        let mut f64s = (-2.0f64).to_le_bytes().to_vec();
        f64s.extend(1e300f64.to_le_bytes());
        assert_eq!(decode_pcm(&f64s, WaveFormat::F64le), [-2.0, 0.0]);
    }

    #[test]
    fn test_decode_alaw() {
        // 0xd5 and 0x55 are the smallest values, 0xaa and 0x2a the largest
        let points = decode_pcm(&[0xd5, 0x55, 0xaa, 0x2a], WaveFormat::Alaw);
        assert_eq!(points, [8.0, -8.0, 32_256.0, -32_256.0].map(|v: f32| v / 32_768.0));
    }

    #[test]
    fn test_encode_rounds_half_up_and_limits() {
        let mut out = [0u8; 10];
        let points = vec![vec![0.5 / 32_768.0, -0.5 / 32_768.0, -1.5 / 32_768.0, 2.0, -1.0]];
        assert_eq!(encode_pcm_s16le(&points, &mut out, 1.0), 1);
        let values: Vec<i16> = out.chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert_eq!(values, [1, 0, -1, 32_767, -32_768]);
    }
}
