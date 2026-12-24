use crate::binary::{BinaryError, BitReader};

use super::field_state::HotValue;
use super::quantized_float::{QuantizedFloatDecoder, QuantizedFloatError};

pub(super) const PRECISE_ANGLE_BITS: u32 = 20;

/// Optional wire declarations used to compile float and angle decoders.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FloatParameters {
    /// Declared bit count. A missing value leaves the codec's default in effect.
    pub bit_count: Option<i32>,
    /// Valve quantization flags, if declared.
    pub flags: Option<i32>,
    /// Declared minimum.
    pub low: Option<f64>,
    /// Declared maximum.
    pub high: Option<f64>,
}

impl FloatParameters {
    fn quantized(self) -> Result<QuantizedFloatDecoder, QuantizedFloatError> {
        QuantizedFloatDecoder::new(
            self.bit_count.unwrap_or_default(),
            self.flags.unwrap_or_default(),
            self.low.unwrap_or(0.0),
            self.high.unwrap_or(1.0),
        )
    }
}

/// A decoded entity field. Vectors and angles fit inline to avoid per-update allocations.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum FieldValue {
    /// A Boolean or fixed-table presence value.
    Bool(bool),
    /// A signed integer.
    Signed(i64),
    /// An unsigned integer or a component presence bit.
    Unsigned(u64),
    /// A scalar float widened to the Python parser's precision.
    Float(f64),
    /// A null-terminated replay string.
    String(String),
    /// A length-prefixed binary block.
    Bytes(Vec<u8>),
    /// An XY vector.
    Vector2([f64; 2]),
    /// An XYZ vector or pitch/yaw/roll angle.
    Vector3([f64; 3]),
    /// A four-component vector or quaternion.
    Vector4([f64; 4]),
}

/// A field codec selected once when the send tables are loaded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decoder(Codec);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Codec {
    Bool,
    Component,
    VarI32,
    VarI64,
    VarU32,
    VarU64,
    FixedI8,
    FixedU8,
    FixedU64,
    HSequence,
    String,
    Bytes,
    Float(FloatCodec),
    Vector2(FloatCodec),
    Vector3(FloatCodec),
    Vector4(FloatCodec),
    Normal,
    Angle(AngleCodec),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FloatCodec {
    Raw,
    Coord,
    SimulationTime,
    RuneTime,
    Quantized(QuantizedFloatDecoder),
}

impl FloatCodec {
    fn compile(encoder: &str, params: FloatParameters) -> Result<Self, QuantizedFloatError> {
        Ok(match encoder {
            "coord" => Self::Coord,
            "simtime" => Self::SimulationTime,
            "runetime" => Self::RuneTime,
            _ if matches!(params.bit_count, Some(1..=31)) => Self::Quantized(params.quantized()?),
            _ => Self::Raw,
        })
    }

    fn decode(self, reader: &mut BitReader<'_>) -> Result<f64, BinaryError> {
        match self {
            Self::Raw => reader.read_float().map(f64::from),
            Self::Coord => reader.read_coord(),
            Self::SimulationTime => Ok(f64::from(reader.read_varuint32()?) * (1.0 / 30.0)),
            Self::RuneTime => Ok(f64::from(f32::from_bits(reader.read_bits(4)?))),
            Self::Quantized(decoder) => decoder.decode(reader),
        }
    }

    fn vector<const N: usize>(self, reader: &mut BitReader<'_>) -> Result<[f64; N], BinaryError> {
        let mut components = [0.0; N];
        for component in &mut components {
            *component = self.decode(reader)?;
        }
        Ok(components)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum AngleCodec {
    PitchYawFloat,
    PitchYaw(u32),
    Float,
    Fixed(u32),
    Precise,
    Coord,
}

impl AngleCodec {
    fn compile(encoder: &str, bit_count: i32) -> Self {
        // The bit reader rejects widths above 32. Convert a negative width to
        // an invalid width as well, so it fails when an angle is read.
        let width = u32::try_from(bit_count).unwrap_or(u32::MAX);
        match (encoder, width) {
            ("qangle_pitch_yaw", 0 | 32) => Self::PitchYawFloat,
            ("qangle_pitch_yaw", _) => Self::PitchYaw(width),
            // Clarity checks 32 before qangle_precise to handle raw float angles.
            (_, 32) => Self::Float,
            ("qangle_precise", _) => Self::Precise,
            (_, 0) => Self::Coord,
            _ => Self::Fixed(width),
        }
    }

    fn decode(self, reader: &mut BitReader<'_>) -> Result<[f64; 3], BinaryError> {
        match self {
            Self::PitchYawFloat => {
                let [x, y] = FloatCodec::Raw.vector(reader)?;
                Ok([x, y, 0.0])
            }
            Self::PitchYaw(bits) => Ok([reader.read_angle(bits)?, reader.read_angle(bits)?, 0.0]),
            Self::Float => FloatCodec::Raw.vector(reader),
            Self::Fixed(bits) => Ok([
                reader.read_angle(bits)?,
                reader.read_angle(bits)?,
                reader.read_angle(bits)?,
            ]),
            Self::Precise | Self::Coord => {
                let present = [
                    reader.read_boolean()?,
                    reader.read_boolean()?,
                    reader.read_boolean()?,
                ];
                let mut angles = [0.0; 3];
                for (angle, has_value) in angles.iter_mut().zip(present) {
                    if has_value {
                        *angle = match self {
                            Self::Precise => reader.read_angle(PRECISE_ANGLE_BITS)?,
                            _ => reader.read_coord()?,
                        };
                    }
                }
                Ok(angles)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum HotCodec {
    VarU32,
    QuantizedNoFlags,
    VarI32,
    FloatRaw,
    AnglePitchYaw,
    Bool,
    QuantizedWithFlags,
    FixedU64,
    FixedU8,
    FixedI8,
    FloatSimTime,
    VarU64,
    VarI64,
    Component,
    HSequence,
    Cold,
}

impl Decoder {
    /// A nested fixed table's presence decoder.
    pub const BOOLEAN: Self = Self(Codec::Bool);

    /// A nested variable table or array's length decoder.
    pub const UNSIGNED: Self = Self(Codec::VarU32);

    /// Compile a scalar or fixed-array codec from a field's type and wire declarations.
    ///
    /// # Errors
    ///
    /// Returns an error for quantization settings the bit reader cannot represent.
    pub fn for_field(
        base_type: &str,
        encoder: &str,
        params: FloatParameters,
    ) -> Result<Self, QuantizedFloatError> {
        if encoder == "fixed8" {
            return Ok(Self::for_array_element(base_type, encoder));
        }
        let codec = match base_type {
            "float32" => Codec::Float(FloatCodec::compile(encoder, params)?),
            "CNetworkedQuantizedFloat" => Codec::Float(FloatCodec::Quantized(params.quantized()?)),
            "Vector" | "VectorWS" if encoder == "normal" => Codec::Normal,
            "Vector" | "VectorWS" => Codec::Vector3(FloatCodec::compile(encoder, params)?),
            "Vector2D" => Codec::Vector2(FloatCodec::compile(encoder, params)?),
            "Vector4D" | "Quaternion" => Codec::Vector4(FloatCodec::compile(encoder, params)?),
            "uint64" | "CStrongHandle" if encoder == "fixed64" => Codec::FixedU64,
            "uint64" | "CStrongHandle" => Codec::VarU64,
            "QAngle" => Codec::Angle(AngleCodec::compile(
                encoder,
                params.bit_count.unwrap_or_default(),
            )),
            _ => return Ok(Self::for_array_element(base_type, encoder)),
        };
        Ok(Self(codec))
    }

    /// Compile a variable-array element codec from its base type and owning field's encoder.
    ///
    /// Variable-array elements use the direct type table and the fixed8 override.
    /// Factories that require a separate set of field parameters do not apply.
    #[must_use]
    pub fn for_array_element(base_type: &str, encoder: &str) -> Self {
        let codec = match (encoder, base_type) {
            ("fixed8", "int8") => Codec::FixedI8,
            ("fixed8", _) | (_, "BloodType") => Codec::FixedU8,
            (_, "bool") => Codec::Bool,
            (_, "int8" | "int16" | "int32" | "AbilityID_t" | "PlayerID_t" | "HeroID_t") => {
                Codec::VarI32
            }
            (_, "int64") => Codec::VarI64,
            (_, "HeroFacetKey_t" | "MatchID_t" | "ResourceId_t") => Codec::VarU64,
            (_, "HSequence") => Codec::HSequence,
            (_, "CBodyComponent" | "CPhysicsComponent" | "CRenderComponent") => Codec::Component,
            (_, "char" | "CUtlString" | "CUtlSymbolLarge" | "CGlobalSymbol") => Codec::String,
            (_, "CUtlBinaryBlock") => Codec::Bytes,
            (_, "GameTime_t") => Codec::Float(FloatCodec::Raw),
            _ => Codec::VarU32,
        };
        Self(codec)
    }

    /// Whether this decoder consumes an unsigned 32-bit varint.
    #[must_use]
    pub const fn reads_unsigned_varint(self) -> bool {
        matches!(self.0, Codec::VarU32)
    }

    /// Decode one field value at the reader's current bit position.
    ///
    /// # Errors
    ///
    /// Returns a bit-reader error if the encoded value is truncated or invalid.
    pub fn decode(self, reader: &mut BitReader<'_>) -> Result<FieldValue, BinaryError> {
        use FieldValue::{Bool, Bytes, Float, Signed, String, Unsigned, Vector2, Vector3, Vector4};

        Ok(match self.0 {
            Codec::Bool => Bool(reader.read_boolean()?),
            Codec::Component => Unsigned(u64::from(reader.read_bits(1)?)),
            Codec::VarI32 => Signed(i64::from(reader.read_varint32()?)),
            Codec::VarI64 => Signed(reader.read_varint64()?),
            Codec::VarU32 => Unsigned(u64::from(reader.read_varuint32()?)),
            Codec::VarU64 => Unsigned(reader.read_varuint64()?),
            Codec::FixedI8 => Signed(i64::from(reader.read_bits(8)? as i8)),
            Codec::FixedU8 => Unsigned(u64::from(reader.read_bits(8)?)),
            Codec::FixedU64 => Unsigned(reader.read_le_uint64()?),
            Codec::HSequence => Signed(i64::from(reader.read_varuint32()?) - 1),
            Codec::String => String(reader.read_string()?),
            Codec::Bytes => {
                let length = reader.read_varuint32()? as usize;
                Bytes(reader.read_bytes(length)?)
            }
            Codec::Float(codec) => Float(codec.decode(reader)?),
            Codec::Vector2(codec) => Vector2(codec.vector(reader)?),
            Codec::Vector3(codec) => Vector3(codec.vector(reader)?),
            Codec::Vector4(codec) => Vector4(codec.vector(reader)?),
            Codec::Normal => Vector3(reader.read_3bit_normal()?),
            Codec::Angle(codec) => Vector3(codec.decode(reader)?),
        })
    }

    pub(super) fn compile_hot(
        self,
        quantized: &mut Vec<QuantizedFloatDecoder>,
        cold: &mut Vec<Decoder>,
    ) -> (HotCodec, u32) {
        match self.0 {
            Codec::VarU32 => (HotCodec::VarU32, 0),
            Codec::VarI32 => (HotCodec::VarI32, 0),
            Codec::Bool => (HotCodec::Bool, 0),
            Codec::FixedU64 => (HotCodec::FixedU64, 0),
            Codec::FixedU8 => (HotCodec::FixedU8, 0),
            Codec::FixedI8 => (HotCodec::FixedI8, 0),
            Codec::VarU64 => (HotCodec::VarU64, 0),
            Codec::VarI64 => (HotCodec::VarI64, 0),
            Codec::Component => (HotCodec::Component, 0),
            Codec::HSequence => (HotCodec::HSequence, 0),
            Codec::Float(FloatCodec::Raw) => (HotCodec::FloatRaw, 0),
            Codec::Float(FloatCodec::SimulationTime) => (HotCodec::FloatSimTime, 0),
            Codec::Float(FloatCodec::Quantized(qf)) => {
                if qf.is_no_scale() {
                    (HotCodec::FloatRaw, 0)
                } else {
                    let idx = quantized.len() as u32;
                    quantized.push(qf);
                    if qf.flags() == 0 {
                        (HotCodec::QuantizedNoFlags, idx)
                    } else {
                        (HotCodec::QuantizedWithFlags, idx)
                    }
                }
            }
            Codec::Angle(AngleCodec::PitchYaw(bits)) => (HotCodec::AnglePitchYaw, bits),
            Codec::String
            | Codec::Bytes
            | Codec::Normal
            | Codec::Float(FloatCodec::Coord | FloatCodec::RuneTime)
            | Codec::Vector2(_)
            | Codec::Vector3(_)
            | Codec::Vector4(_)
            | Codec::Angle(_) => {
                let idx = cold.len() as u32;
                cold.push(self);
                (HotCodec::Cold, idx)
            }
        }
    }
}

#[inline]
pub(super) fn decode_angle_pitch_yaw(
    arg: u32,
    reader: &mut BitReader<'_>,
) -> Result<FieldValue, BinaryError> {
    if arg != 0 && arg <= 16 {
        let raw = reader.read_bits_known(arg * 2)?;
        let mask = (1u32 << arg) - 1;
        let scale = 360.0 / ((1u64 << arg) as f64);
        Ok(FieldValue::Vector3([
            f64::from(raw & mask) * scale,
            f64::from(raw >> arg) * scale,
            0.0,
        ]))
    } else {
        Ok(FieldValue::Vector3([
            reader.read_angle(arg)?,
            reader.read_angle(arg)?,
            0.0,
        ]))
    }
}

#[inline]
pub(super) fn decode_hot_scalar(
    codec: HotCodec,
    arg: u32,
    reader: &mut BitReader<'_>,
    quantized: &[QuantizedFloatDecoder],
) -> Result<HotValue, BinaryError> {
    use HotValue::{Bool, Float, Signed, Unsigned};

    Ok(match codec {
        HotCodec::VarU32 => Unsigned(u64::from(reader.read_varuint32()?)),
        HotCodec::QuantizedNoFlags => Float(quantized[arg as usize].decode_no_flags(reader)?),
        HotCodec::VarI32 => Signed(i64::from(reader.read_varint32()?)),
        HotCodec::FloatRaw => Float(f64::from(reader.read_float()?)),
        HotCodec::Bool => Bool(reader.read_boolean()?),
        HotCodec::QuantizedWithFlags => Float(quantized[arg as usize].decode(reader)?),
        HotCodec::FixedU64 => Unsigned(reader.read_le_uint64()?),
        HotCodec::FixedU8 => Unsigned(u64::from(reader.read_bits_known(8)?)),
        HotCodec::FixedI8 => Signed(i64::from(reader.read_bits_known(8)? as i8)),
        _ => return decode_cold_scalar(codec, arg, reader),
    })
}

#[cold]
#[inline(never)]
fn decode_cold_scalar(
    codec: HotCodec,
    _arg: u32,
    reader: &mut BitReader<'_>,
) -> Result<HotValue, BinaryError> {
    use HotValue::{Float, Signed, Unsigned};

    Ok(match codec {
        HotCodec::FloatSimTime => Float(f64::from(reader.read_varuint32()?) * (1.0 / 30.0)),
        HotCodec::VarU64 => Unsigned(reader.read_varuint64()?),
        HotCodec::VarI64 => Signed(reader.read_varint64()?),
        HotCodec::Component => Unsigned(u64::from(reader.read_bits_known(1)?)),
        HotCodec::HSequence => Signed(i64::from(reader.read_varuint32()?) - 1),
        HotCodec::AnglePitchYaw | HotCodec::Cold => {
            unreachable!("non-scalar codec handled by caller")
        }
        _ => unreachable!("hot scalar codec handled in decode_hot_scalar"),
    })
}

pub(super) fn decode_hot(
    codec: HotCodec,
    arg: u32,
    reader: &mut BitReader<'_>,
    quantized: &[QuantizedFloatDecoder],
    cold: &[Decoder],
) -> Result<FieldValue, BinaryError> {
    match codec {
        HotCodec::AnglePitchYaw => decode_angle_pitch_yaw(arg, reader),
        HotCodec::Cold => cold[arg as usize].decode(reader),
        other => decode_hot_scalar(other, arg, reader, quantized).map(HotValue::into_field_value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angle_pitch_yaw_batch_is_bit_exact_with_read_angle() {
        for bits in 1..=16u32 {
            let mask = (1u64 << bits) - 1;
            let samples = [0u64, 1, mask / 2, mask];
            for &pitch in &samples {
                for &yaw in &samples {
                    let word = pitch | (yaw << bits);
                    let bytes = word.to_le_bytes();
                    let mut r_hot = BitReader::new(&bytes);
                    let mut r_ref = BitReader::new(&bytes);
                    let got =
                        decode_hot(HotCodec::AnglePitchYaw, bits, &mut r_hot, &[], &[]).unwrap();
                    let expected = FieldValue::Vector3([
                        r_ref.read_angle(bits).unwrap(),
                        r_ref.read_angle(bits).unwrap(),
                        0.0,
                    ]);
                    match (got, expected) {
                        (FieldValue::Vector3(a), FieldValue::Vector3(b)) => {
                            assert_eq!(a[0].to_bits(), b[0].to_bits(), "bits={bits}");
                            assert_eq!(a[1].to_bits(), b[1].to_bits(), "bits={bits}");
                            assert_eq!(a[2].to_bits(), b[2].to_bits(), "bits={bits}");
                        }
                        _ => unreachable!(),
                    }
                    assert_eq!(r_hot.bit_pos(), r_ref.bit_pos());
                }
            }
        }
    }
}
