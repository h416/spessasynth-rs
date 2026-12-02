//! A modulator source curve stored in an SFe bank (curve type 4).
//! Ported from: src/soundbank/basic_soundbank/custom_curve.ts
//!
//! Not ported (API only, no effect on the MIDI-to-WAV output): the links to the elements that use a curve
//! (`linkedTo`, `useCount`, `linkTo`, `unlinkFrom`), `setPoints`, `copyFrom` and `write`. They keep the curves of
//! an edited bank consistent, or write them to a new bank. A Rust curve is shared by the sources that use it (`Arc`)
//! and never changes after loading, so `points` is built on each call instead of cached (`POINTS_CACHE`).

use crate::utils::byte_functions::little_endian::read_little_endian_indexed;
use crate::utils::indexed_array::IndexedByteArray;

/// The size of the start table at the front of a curve's packed data.
/// A curve keeps its points in one `u16` array: the start table first, then every x, then every y.
/// Entry c of the start table is one more than the last point with x <= c * 512, 0 if there is none,
/// so `get_y` only searches the points of one bucket.
/// Equivalent to: START_SIZE
const START_SIZE: usize = 33;

/// A single point of a [`CustomCurve`].
/// Equivalent to: CustomCurvePoint
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomCurvePoint {
    /// The source value, 0 to 16,384, after the center-max mapping of SFe 4.0, section 7.2.
    /// A 7-bit value `v` up to 64 is at `v * 128`, above it at `round(8192 + 8192 * (v - 64) / 63)`, so 127 is 16,384.
    /// A 14-bit value `w` up to 8192 is at `w`, above it at `round(8192 + 8192 * (w - 8192) / 8191)`.
    pub x: i32,
    /// The output, 0 to 16,384. A unipolar source outputs `y / 16384`, a bipolar source `(y - 8192) / 8192`.
    pub y: i32,
}

/// A modulator source curve stored in an SFe bank (curve type 4).
/// The value between two points is linearly interpolated.
///
/// The first point should be at `x = 0` and the last at `x = 16384`. `x` never decreases, and two points at the
/// same `x` make a vertical step.
/// Equivalent to: class CustomCurve
#[derive(Clone, Debug)]
pub struct CustomCurve {
    /// The name of the curve, up to 40 characters are written.
    pub name: String,
    // The start table and the points (see START_SIZE)
    data: Vec<u16>,
}

/// Custom curves are the same only if their points are.
/// Equivalent to: isIdentical(other)
impl PartialEq for CustomCurve {
    fn eq(&self, other: &Self) -> bool {
        self.is_identical(other)
    }
}

impl CustomCurve {
    /// Creates a new custom curve. `points` are ordered by `x`, at least two and at most 65,535 are needed.
    /// Returns the error message of the TS constructor if the points are invalid.
    /// Equivalent to: constructor(points, name)
    pub fn new(points: &[CustomCurvePoint], name: &str) -> Result<Self, String> {
        let data = Self::pack(points)?;
        Ok(Self::from_packed(data, name))
    }

    /// The curve points, ordered by `x`.
    /// Equivalent to: get points
    pub fn points(&self) -> Vec<CustomCurvePoint> {
        let count = self.point_count();
        (0..count)
            .map(|i| CustomCurvePoint {
                x: self.data[START_SIZE + i] as i32,
                y: self.data[START_SIZE + count + i] as i32,
            })
            .collect()
    }

    /// The number of points in the curve.
    /// Equivalent to: get pointCount
    pub fn point_count(&self) -> usize {
        (self.data.len() - START_SIZE) >> 1
    }

    /// Reads a curve's points from its record in the CURV chunk, without making point objects.
    /// `data` is the chunk data, at the first point.
    /// Returns the error message if the points are invalid. The data's index is then left inside the record.
    /// Equivalent to: CustomCurve.read(data, pointCount, name)
    pub fn read(
        data: &mut IndexedByteArray,
        point_count: usize,
        name: &str,
    ) -> Result<Self, String> {
        let mut packed = vec![0u16; START_SIZE + 2 * point_count];
        for i in 0..point_count {
            let x = read_little_endian_indexed(data, 2);
            let y = read_little_endian_indexed(data, 2);
            if x > 16_384 || y > 16_384 {
                return Err(format!("Custom curve point {i} ({x}, {y}) is out of range!"));
            }
            packed[START_SIZE + i] = x as u16;
            packed[START_SIZE + point_count + i] = y as u16;
        }
        Self::finish_packed(&mut packed)?;
        Ok(Self::from_packed(packed, name))
    }

    /// Makes a curve from packed points that are already checked.
    /// Equivalent to: fromPacked(data, name) (private static)
    fn from_packed(data: Vec<u16>, name: &str) -> Self {
        Self {
            name: name.to_string(),
            data,
        }
    }

    /// Validates the points and packs them.
    /// Equivalent to: pack(points) (private static)
    fn pack(points: &[CustomCurvePoint]) -> Result<Vec<u16>, String> {
        if points.len() > 0xff_ff {
            return Err(format!(
                "A custom curve can have at most 65535 points, got {}.",
                points.len()
            ));
        }
        let count = points.len();
        let mut data = vec![0u16; START_SIZE + 2 * count];
        for (i, p) in points.iter().enumerate() {
            // Checked before storing, as the array would wrap or truncate the value
            if p.x < 0 || p.x > 16_384 || p.y < 0 || p.y > 16_384 {
                return Err(format!(
                    "Custom curve point {} ({}, {}) is out of range.",
                    i, p.x, p.y
                ));
            }
            data[START_SIZE + i] = p.x as u16;
            data[START_SIZE + count + i] = p.y as u16;
        }
        Self::finish_packed(&mut data)?;
        Ok(data)
    }

    /// Checks the count and the order of the packed points and fills the start table.
    /// The range is checked by `pack` and `read`, as they store the points.
    /// Equivalent to: finishPacked(data) (private static)
    fn finish_packed(data: &mut [u16]) -> Result<(), String> {
        let count = (data.len() - START_SIZE) >> 1;
        if count < 2 {
            return Err(format!("A custom curve needs at least 2 points, got {count}."));
        }
        for i in 1..count {
            let x = data[START_SIZE + i];
            if x < data[START_SIZE + i - 1] {
                return Err(format!(
                    "Custom curve point {} goes back in x ({} to {}).",
                    i,
                    data[START_SIZE + i - 1],
                    x
                ));
            }
        }
        let mut i: i32 = -1;
        for c in 0..START_SIZE {
            let x = (c * 512) as u16;
            while i < count as i32 - 1 && data[START_SIZE + (i + 1) as usize] <= x {
                i += 1;
            }
            data[c] = (i + 1) as u16;
        }
        Ok(())
    }

    /// Custom curves are the same only if their points are.
    /// Equivalent to: isIdentical(other)
    pub fn is_identical(&self, other: &CustomCurve) -> bool {
        let a = &self.data;
        let b = &other.data;
        if a.len() != b.len() {
            return false;
        }
        // The start tables are made from the points, so they match when the points do
        a[START_SIZE..] == b[START_SIZE..]
    }

    /// Gets the curve's `y` for a source value (0 to 16,384).
    /// At a vertical step, the last point with that `x` wins.
    /// Equivalent to: getY(x)
    pub fn get_y(&self, x: i32) -> f64 {
        let data = &self.data;
        let count = (data.len() - START_SIZE) >> 1;
        let last = count as i32 - 1;
        let ys = START_SIZE + count;
        // The last point with px <= x is between the start entries of this bucket and the next.
        // Binary search
        let bucket = (x >> 9) as usize;
        let mut i = data[bucket] as i32 - 1;
        let mut high = if bucket < START_SIZE - 1 {
            data[bucket + 1] as i32 - 1
        } else {
            last
        };
        while i < high {
            let middle = (i + high + 1) >> 1;
            if data[START_SIZE + middle as usize] as i32 <= x {
                i = middle;
            } else {
                high = middle - 1;
            }
        }
        if i < 0 {
            return data[ys] as f64;
        }
        if i == last {
            return data[ys + last as usize] as f64;
        }
        let i = i as usize;
        let ax = data[START_SIZE + i] as f64;
        let ay = data[ys + i] as f64;
        ay + ((data[ys + i + 1] as f64 - ay) * (x as f64 - ax)) / (data[START_SIZE + i + 1] as f64 - ax)
    }

    /// Gets the output of a source using this curve.
    /// `raw` is the source value, 0 to 16,384.
    /// Returns 0 to 1, or -1 to 1 when bipolar.
    /// Equivalent to: getValue(raw, isBipolar, isNegative)
    pub fn get_value(&self, raw: usize, is_bipolar: bool, is_negative: bool) -> f32 {
        let raw = raw as i32;
        // The reversed value is 16384 - x like the SF2 curves, so 64 stays the center
        let x = if is_negative { 16_384 - raw } else { raw };
        let y = self.get_y(x);
        // Rounded to a float like the built-in curve tables
        (if is_bipolar {
            (y - 8192.0) / 8192.0
        } else {
            y / 16_384.0
        }) as f32
    }
}

impl std::fmt::Display for CustomCurve {
    /// Equivalent to: toString()
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.name.is_empty() {
            write!(f, "Custom curve ({} points)", self.point_count())
        } else {
            write!(f, "{}", self.name)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i32, y: i32) -> CustomCurvePoint {
        CustomCurvePoint { x, y }
    }

    #[test]
    fn interpolates_between_points() {
        let c = CustomCurve::new(&[p(0, 0), p(16_384, 16_384)], "").unwrap();
        assert_eq!(c.get_value(8192, false, false), 0.5);
        assert_eq!(c.get_value(8192, true, false), 0.0);
        assert!((c.get_value(100, false, false) - 100.0 / 16_384.0).abs() < 1e-7);
        assert_eq!(c.get_value(0, false, true), 1.0);
    }

    #[test]
    fn vertical_step_takes_the_last_point() {
        let c = CustomCurve::new(&[p(0, 0), p(8192, 0), p(8192, 16_384), p(16_384, 16_384)], "").unwrap();
        assert_eq!(c.get_value(8192, false, false), 1.0);
        assert_eq!(c.get_value(8191, false, false), 0.0);
    }

    #[test]
    fn rejects_invalid_points() {
        assert!(CustomCurve::new(&[p(0, 0)], "").is_err());
        assert!(CustomCurve::new(&[p(0, 0), p(-1, 0)], "").is_err());
        assert!(CustomCurve::new(&[p(10, 0), p(5, 0)], "").is_err());
    }

    #[test]
    fn points_round_trip() {
        let points = [p(0, 3), p(512, 7), p(512, 9), p(16_384, 16_384)];
        let c = CustomCurve::new(&points, "").unwrap();
        assert_eq!(c.points(), points.to_vec());
        assert_eq!(c.point_count(), 4);
    }
}
