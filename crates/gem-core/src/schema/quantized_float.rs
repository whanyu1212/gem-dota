//! Quantized floats for Source 2 networked fields.
//!
//! The wire flags follow the single-precision decisions in Manta's
//! `quantizedfloat.go`. Decoded values preserve gem's double-precision arithmetic.

use std::fmt;

use crate::binary::{BinaryError, BitReader};

const ROUND_DOWN: i32 = 1 << 0;
const ROUND_UP: i32 = 1 << 1;
const ENCODE_ZERO: i32 = 1 << 2;
const ENCODE_INTEGERS: i32 = 1 << 3;
const ROUNDING_FLAGS: i32 = ROUND_DOWN | ROUND_UP | ENCODE_ZERO;
const PRECISION_MULTIPLIERS: [f32; 5] = [0.9999, 0.99, 0.9, 0.8, 0.7];

/// An invalid quantized float setting from a send-table field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantizedFloatError {
    /// A quantized field specified a negative width.
    NegativeBitCount(i32),
    /// Encoding the integer range would require more than 32 bits.
    IntegerBitCountTooWide(u32),
    /// The integer range could not be inferred from non-finite bounds.
    NonFiniteIntegerRange,
    /// Finite quantization arithmetic exceeded the single-precision range.
    Float32Overflow,
    /// A flag's quantized value could not be converted to an integer.
    NonFiniteQuantization,
}

impl fmt::Display for QuantizedFloatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NegativeBitCount(width) => {
                write!(f, "negative quantized float bit count {width}")
            }
            Self::IntegerBitCountTooWide(width) => {
                write!(f, "quantized float integer bit count {width} exceeds 32")
            }
            Self::NonFiniteIntegerRange => f.write_str("non-finite quantized float integer range"),
            Self::Float32Overflow => f.write_str("quantization arithmetic exceeds float32 range"),
            Self::NonFiniteQuantization => f.write_str("non-finite flag quantization result"),
        }
    }
}

impl std::error::Error for QuantizedFloatError {}

/// Decodes one field's quantized floats using its send-table settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuantizedFloatDecoder {
    bit_count: u32,
    flags: i32,
    low: f64,
    high: f64,
    range: f64,
    decode_multiplier: f64,
    no_scale: bool,
}

impl QuantizedFloatDecoder {
    /// Computes the transmitted width, adjusted bounds, and flag bits for a field.
    ///
    /// A width of zero or at least 32 selects raw IEEE 754 single-precision values,
    /// independent of the flags and bounds.
    ///
    /// # Errors
    ///
    /// Returns an error for negative widths, unsupported integer widths, or bounds
    /// that make the quantization arithmetic invalid.
    pub fn new(
        bit_count: i32,
        flags: i32,
        low: f64,
        high: f64,
    ) -> Result<Self, QuantizedFloatError> {
        let bit_count = u32::try_from(bit_count)
            .map_err(|_| QuantizedFloatError::NegativeBitCount(bit_count))?;
        if bit_count == 0 || bit_count >= 32 {
            return Ok(Self {
                bit_count: 32,
                flags: 0,
                low: 0.0,
                high: 0.0,
                range: 0.0,
                decode_multiplier: 0.0,
                no_scale: true,
            });
        }

        let flags = validate_flags(flags, low, high);
        let mut adjusted_low = low;
        let mut adjusted_high = high;
        let mut adjusted_width = bit_count;
        let offset = (high - low) / f64::from(1u32 << bit_count);

        if flags & ROUND_DOWN != 0 {
            adjusted_high -= offset;
        } else if flags & ROUND_UP != 0 {
            adjusted_low += offset;
        }
        if flags & ENCODE_INTEGERS != 0 {
            let delta = high - low;
            if delta.is_nan() || delta == f64::INFINITY {
                return Err(QuantizedFloatError::NonFiniteIntegerRange);
            }
            let exponent = delta.max(1.0).log2().ceil() as u32;
            adjusted_width = bit_count.max(exponent + 1);
            if adjusted_width > 32 {
                return Err(QuantizedFloatError::IntegerBitCountTooWide(adjusted_width));
            }
            let range = f64::from(1u32 << exponent);
            let offset = range / (1u64 << adjusted_width) as f64;
            adjusted_high = adjusted_low + range - offset;
        }

        Ok(Self {
            bit_count: adjusted_width,
            flags: transmitted_flags(bit_count, flags, low, high)?,
            low: adjusted_low,
            high: adjusted_high,
            range: adjusted_high - adjusted_low,
            decode_multiplier: 1.0 / ((1u64 << adjusted_width) - 1) as f64,
            no_scale: false,
        })
    }

    /// Returns the effective payload width, excluding optional flag bits.
    #[must_use]
    pub const fn bit_count(&self) -> u32 {
        self.bit_count
    }

    /// Returns the flags that survived validation and quantization.
    #[must_use]
    pub const fn flags(&self) -> i32 {
        self.flags
    }

    /// Returns the adjusted lower bound.
    #[must_use]
    pub const fn low(&self) -> f64 {
        self.low
    }

    /// Returns the adjusted upper bound.
    #[must_use]
    pub const fn high(&self) -> f64 {
        self.high
    }

    /// Returns whether this decoder reads a raw 32-bit float without scaling.
    #[inline]
    #[must_use]
    pub(super) const fn is_no_scale(&self) -> bool {
        self.no_scale
    }

    /// Reads the payload directly when no flag bits were transmitted.
    ///
    /// # Errors
    ///
    /// Returns an error if the input ends before `self.bit_count` bits can be read.
    #[inline]
    pub(super) fn decode_no_flags(&self, reader: &mut BitReader<'_>) -> Result<f64, BinaryError> {
        let raw = f64::from(reader.read_bits_known(self.bit_count)?);
        Ok(self.low + self.range * raw * self.decode_multiplier)
    }

    /// Reads the transmitted flag bits and payload needed for one float.
    ///
    /// # Errors
    ///
    /// Returns an error if the input ends before the value is complete.
    #[inline]
    pub fn decode(&self, reader: &mut BitReader<'_>) -> Result<f64, BinaryError> {
        if self.no_scale {
            return Ok(f64::from(f32::from_bits(reader.read_bits_known(32)?)));
        }
        if self.flags != 0 {
            if self.flags & ROUND_DOWN != 0 && reader.read_boolean()? {
                return Ok(self.low);
            }
            if self.flags & ROUND_UP != 0 && reader.read_boolean()? {
                return Ok(self.high);
            }
            if self.flags & ENCODE_ZERO != 0 && reader.read_boolean()? {
                return Ok(0.0);
            }
        }
        self.decode_no_flags(reader)
    }
}

fn validate_flags(mut flags: i32, low: f64, high: f64) -> i32 {
    if flags & ENCODE_INTEGERS != 0 {
        return flags & !ROUNDING_FLAGS;
    }
    if flags & ENCODE_ZERO == 0 {
        return flags;
    }

    if (low == 0.0 && flags & ROUND_DOWN != 0) || (high == 0.0 && flags & ROUND_UP != 0) {
        flags &= !ENCODE_ZERO;
    } else if low == 0.0 {
        flags = (flags & !ENCODE_ZERO) | ROUND_DOWN;
    } else if high == 0.0 {
        flags = (flags & !ENCODE_ZERO) | ROUND_UP;
    } else if low > 0.0 || high < 0.0 {
        flags &= !ENCODE_ZERO;
    }
    flags
}

fn narrow(value: f64) -> Result<f32, QuantizedFloatError> {
    let rounded = value as f32;
    if value.is_finite() && rounded.is_infinite() {
        return Err(QuantizedFloatError::Float32Overflow);
    }
    Ok(rounded)
}

fn transmitted_flags(
    bit_count: u32,
    mut flags: i32,
    low: f64,
    high: f64,
) -> Result<i32, QuantizedFloatError> {
    let mut low = narrow(low)?;
    let mut high = narrow(high)?;
    if flags & ENCODE_INTEGERS != 0 {
        return Ok(flags);
    }

    let steps = 1u32 << bit_count;
    let offset = narrow(f64::from(high) - f64::from(low))? / steps as f32;
    if flags & ROUND_DOWN != 0 {
        high -= offset;
    } else if flags & ROUND_UP != 0 {
        low += offset;
    }

    let range = narrow(f64::from(high) - f64::from(low))?;
    let max_index = steps - 1;
    let multiplier = high_low_multiplier(max_index, range)?;
    let decode_multiplier = 1.0 / max_index as f32;
    let quantize = |value: f32| {
        if value < low {
            return Ok(low);
        }
        if value > high {
            return Ok(high);
        }
        let index = (value - low) * multiplier;
        if !index.is_finite() {
            return Err(QuantizedFloatError::NonFiniteQuantization);
        }
        // Truncation preserves the integer conversion followed by a float32 cast.
        let fraction = index.trunc() * decode_multiplier;
        let distance = narrow(f64::from(range) * f64::from(fraction))?;
        narrow(f64::from(low) + f64::from(distance))
    };

    for (flag, value) in [(ROUND_DOWN, low), (ROUND_UP, high), (ENCODE_ZERO, 0.0)] {
        if flags & flag != 0 && quantize(value)? == value {
            flags &= !flag;
        }
    }
    Ok(flags)
}

fn high_low_multiplier(max_index: u32, range: f32) -> Result<f32, QuantizedFloatError> {
    let max_index_f32 = max_index as f32;
    // The single-precision maximum can round above the exact integer limit.
    let limit = f64::from(max_index).min(f64::from(max_index_f32));
    let ideal = if range == 0.0 {
        max_index_f32
    } else {
        narrow(f64::from(max_index_f32) / f64::from(range))?
    };
    let exceeds_limit = |multiplier| {
        narrow(f64::from(multiplier) * f64::from(range)).map(|product| f64::from(product) > limit)
    };
    let mut multiplier = ideal;
    if exceeds_limit(multiplier)? {
        for adjustment in PRECISION_MULTIPLIERS {
            multiplier = ideal * adjustment;
            if !exceeds_limit(multiplier)? {
                break;
            }
        }
    }

    Ok(multiplier)
}

#[cfg(test)]
mod tests {
    use super::{QuantizedFloatDecoder, QuantizedFloatError};
    use crate::binary::{BinaryError, BitReader};

    #[test]
    fn decodes_unaligned_raw_float() {
        for width in [0, 32, 33] {
            let decoder = QuantizedFloatDecoder::new(width, -1, f64::NAN, f64::INFINITY)
                .expect("no-scale ignores the bounds and flags");
            let raw = (u64::from((-12.5f32).to_bits()) << 1) | 1 | (0b101 << 33);
            let bytes = raw.to_le_bytes();
            let mut reader = BitReader::new(&bytes);
            assert!(reader.read_boolean().unwrap());
            assert_eq!(decoder.decode(&mut reader).unwrap(), -12.5);
            assert_eq!(reader.read_bits(3).unwrap(), 0b101);
            assert_eq!(decoder.bit_count(), 32);
            assert_eq!(decoder.flags(), 0);
        }
    }

    #[test]
    fn preserves_float32_flag_decisions() {
        for (width, flags, low, high, expected) in [
            (2, 5, -1.0, 1.0, 0),
            (7, 6, -1.0, 1.0, 0),
            (8, 2, 0.0, 60.0, 2),
            (10, 2, -25.0, 25.0, 0),
            (10, 4, -64.0, 64.0, 4),
            (25, 2, 0.0, 1.0, 2),
            (31, 1, -100.0, 1000.0, 0),
        ] {
            let decoder = QuantizedFloatDecoder::new(width, flags, low, high).unwrap();
            assert_eq!(decoder.flags(), expected, "width={width}, flags={flags}");
        }
    }

    #[test]
    fn consumes_surviving_flag_bits() {
        for (flags, low, high, value_bits, flagged, regular) in [
            (4, 0.0, -1.0, 8, 0.0, 0.0),
            (2, 0.0, 60.0, 8, 60.0, 0.234375),
            (4, -64.0, 64.0, 10, 0.0, -64.0),
        ] {
            let decoder = QuantizedFloatDecoder::new(value_bits, flags, low, high).unwrap();
            let mut reader = BitReader::new(&[0b1011]);
            assert_eq!(decoder.decode(&mut reader).unwrap(), flagged);
            assert_eq!(reader.read_bits(3).unwrap(), 0b101);

            let bytes = (0b101u16 << (value_bits + 1)).to_le_bytes();
            let mut reader = BitReader::new(&bytes);
            assert_eq!(decoder.decode(&mut reader).unwrap(), regular);
            assert_eq!(reader.read_bits(3).unwrap(), 0b101);
        }
    }

    #[test]
    fn expands_integer_encoding_width() {
        for (width, flags, high, expected_width, expected_flags, expected_high) in [
            (4, 8, 16.0, 5, 8, 15.5),
            (10, -8, 5.0, 10, -8, 7.9921875),
            (4, 15, 16.0, 5, 8, 15.5),
            (31, 8, 2_147_483_648.0, 32, 8, 2_147_483_647.5),
        ] {
            let decoder = QuantizedFloatDecoder::new(width, flags, 0.0, high).unwrap();
            let bits = (1u64 << expected_width) - 1;
            let bytes = (bits | (0b101 << expected_width)).to_le_bytes();
            let mut reader = BitReader::new(&bytes);
            assert_eq!(decoder.bit_count(), expected_width);
            assert_eq!(decoder.flags(), expected_flags);
            assert_eq!(decoder.high(), expected_high);
            assert_eq!(decoder.decode(&mut reader).unwrap(), expected_high);
            assert_eq!(reader.read_bits(3).unwrap(), 0b101);
        }
    }

    #[test]
    fn retains_float64_bounds() {
        let decoder = QuantizedFloatDecoder::new(3, 0, 0.1, 1.6).unwrap();
        let mut reader = BitReader::new(&[0b101_011]);
        assert_eq!(decoder.low(), 0.1);
        assert_eq!(decoder.high(), 1.6);
        assert_eq!(
            decoder.decode(&mut reader).unwrap(),
            0.742_857_142_857_142_8
        );
        assert_eq!(reader.read_bits(3).unwrap(), 0b101);
    }

    #[test]
    fn rejects_invalid_widths() {
        assert_eq!(
            QuantizedFloatDecoder::new(-1, 0, 0.0, 1.0),
            Err(QuantizedFloatError::NegativeBitCount(-1))
        );
        assert_eq!(
            QuantizedFloatDecoder::new(8, 8, 0.0, 2f64.powi(32)),
            Err(QuantizedFloatError::IntegerBitCountTooWide(33))
        );
    }

    #[test]
    fn rejects_arithmetic_overflow() {
        for (flags, high, error) in [
            (0, f64::MAX, QuantizedFloatError::Float32Overflow),
            (8, f64::INFINITY, QuantizedFloatError::NonFiniteIntegerRange),
            (2, f64::INFINITY, QuantizedFloatError::NonFiniteQuantization),
        ] {
            assert_eq!(QuantizedFloatDecoder::new(8, flags, 0.0, high), Err(error));
        }
    }

    #[test]
    fn reports_truncated_scaled_value() {
        let decoder = QuantizedFloatDecoder::new(8, 2, 0.0, 60.0).unwrap();
        let mut reader = BitReader::new(&[0]);
        assert!(matches!(
            decoder.decode(&mut reader),
            Err(BinaryError::BufferRead(_))
        ));
        assert_eq!(reader.rem_bits(), 7);
    }
}
