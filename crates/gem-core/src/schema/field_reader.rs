use std::fmt;

use crate::binary::{BinaryError, BitReader};

use super::decoder::{Decoder, HotCodec, decode_angle_pitch_yaw, decode_hot, decode_hot_scalar};
use super::field_path::read_field_paths_into;
use super::field_state::HotValue;
use super::model::{HotField, HotShapeKind};
use super::{
    FieldPath, FieldPathError, FieldState, FieldStateError, FieldValue, SendTableSchema,
    SerializerId,
};

// Clarity's addressable array lengths by element path depth, matching gem's
// _MAX_INDEX_AT_DEPTH + 1. A deeper array can only be empty.
const LENGTH_LIMIT: [u32; 7] = [2048, 4096, 2048, 256, 128, 16, 16];

/// Failure while decoding a path, resolving its schema, or updating its value.
#[derive(Debug)]
#[non_exhaustive]
pub enum FieldReadError {
    /// The entity's path sequence was truncated or invalid.
    Path(FieldPathError),
    /// A value's wire encoding was not readable.
    Value(BinaryError),
    /// A field could not be applied to the entity state.
    State(FieldStateError),
    /// A serializer ID does not exist in this schema.
    Serializer(SerializerId),
    /// A path indexed outside the serializer's fields.
    FieldIndex {
        /// Serializer that owned this component.
        serializer: SerializerId,
        /// The complete field path.
        path: FieldPath,
        /// Position of the invalid component within the path.
        position: usize,
    },
    /// A decoded array/table length exceeds the supported index range at this depth.
    Length {
        /// Decoded collection length.
        length: u32,
        /// Depth of an element in the collection.
        depth: usize,
        /// Largest length the path format can address at this depth.
        limit: u32,
    },
}

impl fmt::Display for FieldReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(source) => source.fmt(f),
            Self::Value(source) => source.fmt(f),
            Self::State(source) => source.fmt(f),
            Self::Serializer(id) => {
                write!(f, "serializer index {} is outside the schema", id.index())
            }
            Self::FieldIndex {
                serializer,
                path,
                position,
            } => write!(
                f,
                "no field in serializer {} at field path {:?} component {position}",
                serializer.index(),
                path.indices()
            ),
            Self::Length {
                length,
                depth,
                limit,
            } => write!(
                f,
                "decoder desync: variable-length field of length {length} with elements at field-path depth {depth} exceeds the maximum of {limit}; an earlier field was likely read with the wrong decoder"
            ),
        }
    }
}

impl std::error::Error for FieldReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Path(source) => Some(source),
            Self::Value(source) => Some(source),
            Self::State(source) => Some(source),
            _ => None,
        }
    }
}

impl From<FieldPathError> for FieldReadError {
    fn from(error: FieldPathError) -> Self {
        Self::Path(error)
    }
}

impl From<BinaryError> for FieldReadError {
    fn from(error: BinaryError) -> Self {
        Self::Value(error)
    }
}

impl From<FieldStateError> for FieldReadError {
    fn from(error: FieldStateError) -> Self {
        Self::State(error)
    }
}

/// Reusable scratch storage for decoding successive entity deltas.
#[derive(Debug, Default)]
pub struct FieldReader {
    paths: Vec<FieldPath>,
}

impl FieldReader {
    /// Create a field reader that can be reused across entities and schemas.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Read all field paths first, then decode and apply their values in order.
    ///
    /// If the path stream fails, the previous update and state are preserved.
    /// If a value fails, earlier writes from the same update remain applied and
    /// the complete set of decoded paths is available in the entity state.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid paths or schema references, truncated or
    /// invalid values, or a collection length outside the path format's range.
    pub fn read_fields(
        &mut self,
        reader: &mut BitReader<'_>,
        schema: &SendTableSchema,
        serializer: SerializerId,
        state: &mut FieldState,
    ) -> Result<(), FieldReadError> {
        self.read_fields_inner(reader, schema, serializer, state, true)
    }

    pub(crate) fn read_baseline_fields(
        &mut self,
        reader: &mut BitReader<'_>,
        schema: &SendTableSchema,
        serializer: SerializerId,
        state: &mut FieldState,
    ) -> Result<(), FieldReadError> {
        self.read_fields_inner(reader, schema, serializer, state, false)
    }

    #[cold]
    pub(crate) fn commit_paths_from_reader(
        &mut self,
        reader: &mut BitReader<'_>,
        state: &mut FieldState,
    ) {
        if read_field_paths_into(reader, &mut self.paths).is_ok() {
            self.commit_updated_paths(state);
        }
    }

    fn read_fields_inner(
        &mut self,
        reader: &mut BitReader<'_>,
        schema: &SendTableSchema,
        serializer: SerializerId,
        state: &mut FieldState,
        record_updated_paths: bool,
    ) -> Result<(), FieldReadError> {
        read_field_paths_into(reader, &mut self.paths)?;
        let result = if self.paths.is_empty() {
            Ok(())
        } else {
            self.decode_and_apply_paths(reader, schema, serializer, state)
        };
        if record_updated_paths || result.is_err() {
            self.commit_updated_paths(state);
        }
        result
    }

    #[inline]
    fn commit_updated_paths(&mut self, state: &mut FieldState) {
        if (1..=64).contains(&self.paths.len())
            && (8..=128).contains(&self.paths.capacity())
            && let Some(prev) = &mut state.updated_paths
            && (8..=128).contains(&prev.capacity())
        {
            std::mem::swap(&mut self.paths, prev);
            return;
        }
        self.commit_updated_paths_cold(state);
    }

    #[cold]
    #[inline(never)]
    fn commit_updated_paths_cold(&mut self, state: &mut FieldState) {
        if self.paths.is_empty() {
            match &mut state.updated_paths {
                Some(prev) => {
                    if prev.capacity() > 128 {
                        *prev = Vec::new();
                    } else {
                        prev.clear();
                    }
                }
                None => state.updated_paths = Some(Vec::new()),
            }
            return;
        }
        if self.paths.len() > 64 || self.paths.capacity() > 128 {
            match &mut state.updated_paths {
                Some(prev) if self.paths.len() > 64 || prev.capacity() <= 128 => {
                    prev.clear();
                    if prev.capacity() < 8 {
                        prev.reserve(self.paths.len().max(8));
                    }
                    prev.extend_from_slice(&self.paths);
                }
                _ => {
                    let mut owned = Vec::with_capacity(self.paths.len().max(8));
                    owned.extend_from_slice(&self.paths);
                    state.updated_paths = Some(owned);
                }
            }
            if self.paths.capacity() > 128 {
                self.paths = Vec::with_capacity(64);
            }
            return;
        }
        if let Some(prev) = &mut state.updated_paths {
            if (8..=128).contains(&prev.capacity()) {
                // Only reached when self.paths.capacity() < 8 (at most once per FieldReader).
                self.paths.reserve(8 - self.paths.len());
                std::mem::swap(&mut self.paths, prev);
                return;
            }
            if prev.capacity() > 128 {
                // Reclaim a one-time oversized buffer (e.g. creation delta) so subsequent
                // small updates return to the O(1) swap path without migrating huge capacity.
                let mut owned = Vec::with_capacity(self.paths.len().max(8));
                owned.extend_from_slice(&self.paths);
                *prev = owned;
                return;
            }
            prev.clear();
            prev.reserve(self.paths.len().max(8));
            prev.extend_from_slice(&self.paths);
            return;
        }
        let mut owned = Vec::with_capacity(self.paths.len().max(8));
        owned.extend_from_slice(&self.paths);
        state.updated_paths = Some(owned);
    }

    #[inline(never)]
    fn decode_and_apply_paths(
        &self,
        reader: &mut BitReader<'_>,
        schema: &SendTableSchema,
        serializer: SerializerId,
        state: &mut FieldState,
    ) -> Result<(), FieldReadError> {
        let root_fields = schema
            .hot_serializer_fields(serializer)
            .ok_or_else(|| err_serializer(serializer))?;
        let quantized = &schema.hot_quantized;
        let cold = &schema.hot_cold_decoders;

        for path in &self.paths {
            let action = match path.len {
                1 => {
                    let hf = lookup_hot_field(root_fields, serializer, path, 0, path.indices[0])?;
                    resolve_leaf(hf, 1)
                }
                2 => {
                    let hf = lookup_hot_field(root_fields, serializer, path, 0, path.indices[0])?;
                    match hf.shape {
                        HotShapeKind::Simple
                        | HotShapeKind::FixedArray
                        | HotShapeKind::VariableArray => ResolvedDecode::Hot(hf.codec, hf.arg),
                        HotShapeKind::VariableTable => ResolvedDecode::VarU32,
                        HotShapeKind::FixedTable => {
                            let next_id = SerializerId(hf.arg as usize);
                            let next_fields = schema
                                .hot_serializer_fields(next_id)
                                .ok_or_else(|| err_serializer(next_id))?;
                            let hf2 =
                                lookup_hot_field(next_fields, next_id, path, 1, path.indices[1])?;
                            resolve_leaf(hf2, 2)
                        }
                    }
                }
                3 => {
                    let hf = lookup_hot_field(root_fields, serializer, path, 0, path.indices[0])?;
                    match hf.shape {
                        HotShapeKind::Simple | HotShapeKind::FixedArray => {
                            ResolvedDecode::Hot(hf.codec, hf.arg)
                        }
                        HotShapeKind::VariableArray => ResolvedDecode::Length(3),
                        HotShapeKind::FixedTable => {
                            let next_id = SerializerId(hf.arg as usize);
                            let next_fields = schema
                                .hot_serializer_fields(next_id)
                                .ok_or_else(|| err_serializer(next_id))?;
                            let hf1 =
                                lookup_hot_field(next_fields, next_id, path, 1, path.indices[1])?;
                            match hf1.shape {
                                HotShapeKind::Simple
                                | HotShapeKind::FixedArray
                                | HotShapeKind::VariableArray => {
                                    ResolvedDecode::Hot(hf1.codec, hf1.arg)
                                }
                                HotShapeKind::VariableTable => ResolvedDecode::VarU32,
                                HotShapeKind::FixedTable => ResolvedDecode::Deep,
                            }
                        }
                        HotShapeKind::VariableTable => {
                            let next_id = SerializerId(hf.arg as usize);
                            let next_fields = schema
                                .hot_serializer_fields(next_id)
                                .ok_or_else(|| err_serializer(next_id))?;
                            let hf2 =
                                lookup_hot_field(next_fields, next_id, path, 2, path.indices[2])?;
                            resolve_leaf(hf2, 3)
                        }
                    }
                }
                _ => ResolvedDecode::Deep,
            };
            let hot = match action {
                ResolvedDecode::Hot(HotCodec::AnglePitchYaw, arg) => {
                    decode_and_set_cold(
                        reader,
                        schema,
                        serializer,
                        path,
                        state,
                        cold,
                        ColdAction::AnglePitchYaw(arg),
                    )?;
                    continue;
                }
                ResolvedDecode::Hot(HotCodec::Cold, arg) => {
                    decode_and_set_cold(
                        reader,
                        schema,
                        serializer,
                        path,
                        state,
                        cold,
                        ColdAction::Cold(arg),
                    )?;
                    continue;
                }
                ResolvedDecode::Deep => {
                    decode_and_set_cold(
                        reader,
                        schema,
                        serializer,
                        path,
                        state,
                        cold,
                        ColdAction::Deep,
                    )?;
                    continue;
                }
                ResolvedDecode::Hot(codec, arg) => {
                    decode_hot_scalar(codec, arg, reader, quantized)?
                }
                ResolvedDecode::Bool => HotValue::Bool(reader.read_boolean()?),
                ResolvedDecode::VarU32 => HotValue::Unsigned(u64::from(reader.read_varuint32()?)),
                ResolvedDecode::Length(depth) => {
                    HotValue::Unsigned(decode_length_u64(reader, depth)?)
                }
            };
            state.set_hot(path, hot)?;
        }
        Ok(())
    }
}

enum ColdAction {
    AnglePitchYaw(u32),
    Cold(u32),
    Deep,
}

#[cold]
#[inline(never)]
fn decode_and_set_cold(
    reader: &mut BitReader<'_>,
    schema: &SendTableSchema,
    serializer: SerializerId,
    path: &FieldPath,
    state: &mut FieldState,
    cold: &[Decoder],
    action: ColdAction,
) -> Result<(), FieldReadError> {
    let value = match action {
        ColdAction::AnglePitchYaw(arg) => decode_angle_pitch_yaw(arg, reader)?,
        ColdAction::Cold(arg) => cold[arg as usize].decode(reader)?,
        ColdAction::Deep => decode_deep_path(reader, schema, serializer, path, path.indices())?,
    };
    state.set(path, value)?;
    Ok(())
}

enum ResolvedDecode {
    Hot(HotCodec, u32),
    Bool,
    VarU32,
    Length(usize),
    Deep,
}

#[inline(always)]
fn resolve_leaf(hf: HotField, depth: usize) -> ResolvedDecode {
    match hf.shape {
        HotShapeKind::Simple | HotShapeKind::FixedArray => ResolvedDecode::Hot(hf.codec, hf.arg),
        HotShapeKind::FixedTable => ResolvedDecode::Bool,
        HotShapeKind::VariableTable | HotShapeKind::VariableArray => ResolvedDecode::Length(depth),
    }
}

#[inline]
fn lookup_hot_field(
    fields: &[HotField],
    serializer: SerializerId,
    path: &FieldPath,
    position: usize,
    index: i32,
) -> Result<HotField, FieldReadError> {
    match usize::try_from(index)
        .ok()
        .and_then(|idx| fields.get(idx).copied())
    {
        Some(hf) => Ok(hf),
        None => Err(err_field_index(serializer, *path, position)),
    }
}

#[cold]
#[inline(never)]
fn err_serializer(serializer: SerializerId) -> FieldReadError {
    FieldReadError::Serializer(serializer)
}

#[cold]
#[inline(never)]
fn err_field_index(serializer: SerializerId, path: FieldPath, position: usize) -> FieldReadError {
    FieldReadError::FieldIndex {
        serializer,
        path,
        position,
    }
}

#[cold]
#[inline(never)]
fn err_length(length: u32, depth: usize, limit: u32) -> FieldReadError {
    FieldReadError::Length {
        length,
        depth,
        limit,
    }
}

#[inline]
fn decode_length_u64(
    reader: &mut BitReader<'_>,
    element_depth: usize,
) -> Result<u64, FieldReadError> {
    let length = reader.read_varuint32()?;
    let limit = LENGTH_LIMIT.get(element_depth).copied().unwrap_or(0);
    if length > limit {
        return Err(err_length(length, element_depth, limit));
    }
    Ok(u64::from(length))
}

#[inline]
fn decode_length(
    reader: &mut BitReader<'_>,
    element_depth: usize,
) -> Result<FieldValue, FieldReadError> {
    decode_length_u64(reader, element_depth).map(FieldValue::Unsigned)
}

#[inline(never)]
fn decode_deep_path(
    reader: &mut BitReader<'_>,
    schema: &SendTableSchema,
    mut serializer_id: SerializerId,
    path: &FieldPath,
    indices: &[i32],
) -> Result<FieldValue, FieldReadError> {
    let quantized = &schema.hot_quantized;
    let cold = &schema.hot_cold_decoders;
    let mut position = 0;
    loop {
        let fields = schema
            .hot_serializer_fields(serializer_id)
            .ok_or_else(|| err_serializer(serializer_id))?;
        let index = *indices
            .get(position)
            .ok_or_else(|| err_field_index(serializer_id, *path, position))?;
        let hf = lookup_hot_field(fields, serializer_id, path, position, index)?;
        match (hf.shape, indices.len() - position - 1) {
            (HotShapeKind::Simple | HotShapeKind::FixedArray, _)
            | (HotShapeKind::VariableArray, 1) => {
                return Ok(decode_hot(hf.codec, hf.arg, reader, quantized, cold)?);
            }
            (HotShapeKind::FixedTable, 0) => return Ok(FieldValue::Bool(reader.read_boolean()?)),
            (HotShapeKind::VariableTable, 1) => {
                return Ok(FieldValue::Unsigned(u64::from(reader.read_varuint32()?)));
            }
            (HotShapeKind::VariableTable, 0) | (HotShapeKind::VariableArray, _) => {
                return decode_length(reader, indices.len());
            }
            (HotShapeKind::FixedTable, _) => {
                serializer_id = SerializerId(hf.arg as usize);
                position += 1;
            }
            (HotShapeKind::VariableTable, _) => {
                serializer_id = SerializerId(hf.arg as usize);
                position += 2;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use prost::Message;

    use super::{FieldReadError, FieldReader};
    use crate::binary::BitReader;
    use crate::proto::{
        CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
        ProtoFlattenedSerializerT,
    };
    use crate::schema::{FieldPath, FieldState, FieldValue, SerializerId, parse_send_tables};

    #[test]
    fn hot_tables_preserve_all_shapes_and_error_contracts() {
        let field = |name, ty, nested, encoder: Option<i32>, bc: Option<i32>| {
            ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(name),
                var_type_sym: Some(ty),
                field_serializer_name_sym: nested,
                var_encoder_sym: encoder,
                bit_count: bc,
                low_value: bc.map(|_| 0.0),
                high_value: bc.map(|_| 100.0),
                ..Default::default()
            }
        };
        let flat = CsvcMsgFlattenedSerializer {
            symbols: [
                "Root",                     // 0
                "Sub",                      // 1
                "u32_f",                    // 2
                "uint32",                   // 3
                "qf_noscale",               // 4
                "CNetworkedQuantizedFloat", // 5
                "qf_noflags",               // 6
                "float32",                  // 7
                "sub_tbl",                  // 8
                "Sub*",                     // 9
                "arr_u32",                  // 10
                "CUtlVector< uint32 >",     // 11
                "leaf_i32",                 // 12
                "int32",                    // 13
                "raw_f32",                  // 14
            ]
            .map(str::to_owned)
            .to_vec(),
            fields: vec![
                field(2, 3, None, None, None),     // 0: Simple VarU32
                field(4, 5, None, None, Some(32)), // 1: Quantized no_scale -> FloatRaw
                field(6, 7, None, None, Some(8)),  // 2: Quantized no_flags
                field(8, 9, Some(1), None, None),  // 3: FixedTable(Sub)
                field(10, 11, None, None, None),   // 4: VariableArray(VarU32)
                field(12, 13, None, None, None),   // 5: Sub.leaf_i32 (VarI32)
                field(14, 7, None, None, None),    // 6: Sub.raw_f32 (FloatRaw)
            ],
            serializers: vec![
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(0),
                    fields_index: vec![0, 1, 2, 3, 4],
                    ..Default::default()
                },
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(1),
                    fields_index: vec![5, 6],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let send_tables = CDemoSendTables {
            data: Some(flat.encode_length_delimited_to_vec()),
        }
        .encode_to_vec();
        let schema = parse_send_tables(&send_tables, 0, &[]).unwrap();
        let root = schema.serializer_id("Root").unwrap();

        // Empty path stream skips serializer lookup (matches original behavior).
        // Finish is bits [1, 0] -> 0b01 = 0x01 in LSB-first order.
        let mut fr = FieldReader::new();
        let mut state = FieldState::new();
        fr.read_fields(
            &mut BitReader::new(&[0x01]),
            &schema,
            SerializerId(999),
            &mut state,
        )
        .unwrap();
        assert_eq!(state.updated_paths(), Some(&[][..]));

        // Truncated value mid-stream still records decoded updated_paths.
        // Bit 0 = '0' (PlusOne -> [0]), bits 1..=2 = [1, 0] (Finish) => 0b010 = 0x02; no value bits left!
        let err = fr
            .read_fields(&mut BitReader::new(&[0x02]), &schema, root, &mut state)
            .unwrap_err();
        assert!(matches!(err, FieldReadError::Value(_)));
        assert_eq!(
            state.updated_paths(),
            Some(&[FieldPath::try_from(&[0][..]).unwrap()][..])
        );

        // Invalid field index reports FieldIndex.
        // PlusOne x6 => [0..=5] ([5] is out of bounds for Root which has 5 fields);
        // supply enough zero bytes for fields [0..=4] to decode first.
        let err = fr
            .read_fields(
                &mut BitReader::new(&[0x40, 0, 0, 0, 0, 0, 0, 0, 0]),
                &schema,
                root,
                &mut state,
            )
            .unwrap_err();
        assert!(matches!(
            err,
            FieldReadError::FieldIndex { position: 0, .. }
        ));

        // Depth-1 Root field 0 (VarU32):
        // [0] (PlusOne: 0) then Finish (1, 0) + varuint32(42) => (42 << 3) | 0b010 = 0x0152 => [0x52, 0x01].
        let mut ok_state = FieldState::new();
        fr.read_fields(
            &mut BitReader::new(&[0x52, 0x01]),
            &schema,
            root,
            &mut ok_state,
        )
        .unwrap();
        assert_eq!(
            ok_state.get(&FieldPath::try_from(&[0][..]).unwrap()),
            Some(&FieldValue::Unsigned(42))
        );

        // read_baseline_fields skips updated_paths on success, but records them on mid-value error.
        let mut base_state = FieldState::new();
        fr.read_baseline_fields(
            &mut BitReader::new(&[0x52, 0x01]),
            &schema,
            root,
            &mut base_state,
        )
        .unwrap();
        assert_eq!(base_state.updated_paths(), None);
        assert_eq!(
            base_state.get(&FieldPath::try_from(&[0][..]).unwrap()),
            Some(&FieldValue::Unsigned(42))
        );
        let err = fr
            .read_baseline_fields(&mut BitReader::new(&[0x02]), &schema, root, &mut base_state)
            .unwrap_err();
        assert!(matches!(err, FieldReadError::Value(_)));
        assert_eq!(
            base_state.updated_paths(),
            Some(&[FieldPath::try_from(&[0][..]).unwrap()][..])
        );
    }

    #[test]
    fn depth_three_fast_paths_cover_nested_and_variable_shapes() {
        let field = |name, ty, nested, bc: Option<i32>| ProtoFlattenedSerializerFieldT {
            var_name_sym: Some(name),
            var_type_sym: Some(ty),
            field_serializer_name_sym: nested,
            bit_count: bc,
            ..Default::default()
        };
        let flat = CsvcMsgFlattenedSerializer {
            symbols: [
                "Root",                 // 0
                "Sub",                  // 1
                "fixed_sub",            // 2
                "Sub*",                 // 3
                "var_sub",              // 4
                "CUtlVector< Sub* >",   // 5
                "arr_u32",              // 6
                "uint32[4]",            // 7
                "var_u32",              // 8
                "CUtlVector< uint32 >", // 9
                "leaf_u32",             // 10
                "uint32",               // 11
                "nested_fixed",         // 12
                "nested_var",           // 13
            ]
            .map(str::to_owned)
            .to_vec(),
            fields: vec![
                field(2, 3, Some(1), None),  // 0: Root.fixed_sub (FixedTable(Sub))
                field(4, 5, Some(1), None),  // 1: Root.var_sub (VariableTable(Sub))
                field(6, 7, None, None),     // 2: Sub.arr_u32 (FixedArray(VarU32))
                field(8, 9, None, None),     // 3: Sub.var_u32 (VariableArray(VarU32))
                field(10, 11, None, None),   // 4: Sub.leaf_u32 (Simple(VarU32))
                field(12, 3, Some(1), None), // 5: Sub.nested_fixed (FixedTable(Sub))
                field(13, 5, Some(1), None), // 6: Sub.nested_var (VariableTable(Sub))
            ],
            serializers: vec![
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(0),
                    fields_index: vec![0, 1],
                    ..Default::default()
                },
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(1),
                    fields_index: vec![2, 3, 4, 5, 6],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let send_tables = CDemoSendTables {
            data: Some(flat.encode_length_delimited_to_vec()),
        }
        .encode_to_vec();
        let schema = parse_send_tables(&send_tables, 0, &[]).unwrap();
        let root = schema.serializer_id("Root").unwrap();

        let mut fr = FieldReader::new();
        fr.paths = vec![
            FieldPath::try_from(&[0, 0, 2][..]).unwrap(), // FixedTable -> FixedArray[2] = 11
            FieldPath::try_from(&[0, 1, 0][..]).unwrap(), // FixedTable -> VariableArray[0] = 22
            FieldPath::try_from(&[1, 3, 2][..]).unwrap(), // VariableTable[3] -> Simple = 33
            FieldPath::try_from(&[1, 3, 1][..]).unwrap(), // VariableTable[3] -> VariableArray len = 44
            FieldPath::try_from(&[0, 3, 2][..]).unwrap(), // FixedTable -> FixedTable -> Simple = 55 (Deep)
            FieldPath::try_from(&[0, 4, 7][..]).unwrap(), // FixedTable -> VariableTable[7] = 66 (VarU32)
            FieldPath::try_from(&[1, 3, 3][..]).unwrap(), // VariableTable[3] -> FixedTable (Bool = true)
        ];
        // Pack 6 bytes (11, 22, 33, 44, 55, 66) + 1 bit (true) in LSB-first order.
        let packed = [11u8, 22, 33, 44, 55, 66, 1];
        let mut state = FieldState::new();
        fr.decode_and_apply_paths(&mut BitReader::new(&packed), &schema, root, &mut state)
            .unwrap();
        assert_eq!(state.get(&fr.paths[0]), Some(&FieldValue::Unsigned(11)));
        assert_eq!(state.get(&fr.paths[1]), Some(&FieldValue::Unsigned(22)));
        assert_eq!(state.get(&fr.paths[2]), Some(&FieldValue::Unsigned(33)));
        assert_eq!(state.get(&fr.paths[3]), Some(&FieldValue::Unsigned(44)));
        assert_eq!(state.get(&fr.paths[4]), Some(&FieldValue::Unsigned(55)));
        assert_eq!(state.get(&fr.paths[5]), Some(&FieldValue::Unsigned(66)));
        assert_eq!(state.get(&fr.paths[6]), Some(&FieldValue::Bool(true)));

        // Depth-3 invalid field index in VariableTable reports FieldIndex at position 2.
        fr.paths = vec![FieldPath::try_from(&[1, 0, 99][..]).unwrap()];
        let err = fr
            .decode_and_apply_paths(&mut BitReader::new(&[0]), &schema, root, &mut state)
            .unwrap_err();
        assert!(matches!(
            err,
            FieldReadError::FieldIndex { position: 2, .. }
        ));
    }

    #[test]
    fn commit_updated_paths_reuses_and_bounds_buffers() {
        let mut fr = FieldReader::new();
        let mut state = FieldState::new();
        let p0 = FieldPath::try_from(&[0][..]).unwrap();
        let p1 = FieldPath::try_from(&[1][..]).unwrap();

        // Empty path commit stores an empty Vec without allocating heap capacity.
        fr.paths.clear();
        fr.commit_updated_paths(&mut state);
        assert_eq!(state.updated_paths(), Some(&[][..]));
        assert_eq!(state.updated_paths.as_ref().unwrap().capacity(), 0);

        // First non-empty update reserves at least 8 slots; consecutive small updates
        // swap cleanly without leaking or concatenating stale paths across updates.
        let p2 = FieldPath::try_from(&[2][..]).unwrap();
        fr.paths = vec![p0];
        fr.commit_updated_paths(&mut state);
        assert_eq!(state.updated_paths(), Some(&[p0][..]));
        assert!((8..=128).contains(&state.updated_paths.as_ref().unwrap().capacity()));

        let entity_ptr = state.updated_paths.as_ref().unwrap().as_ptr();
        fr.paths = vec![p1];
        fr.commit_updated_paths(&mut state);
        assert_eq!(state.updated_paths(), Some(&[p1][..]));
        assert_ne!(state.updated_paths.as_ref().unwrap().as_ptr(), entity_ptr);

        fr.paths = vec![p2];
        fr.commit_updated_paths(&mut state);
        assert_eq!(state.updated_paths(), Some(&[p2][..]));
        assert!((8..=128).contains(&fr.paths.capacity()));
        assert!((8..=128).contains(&state.updated_paths.as_ref().unwrap().capacity()));

        // A cloned FieldState with exact capacity (< 8) clears old paths and grows to >= 8.
        let mut cloned = state.clone();
        assert_eq!(cloned.updated_paths.as_ref().unwrap().capacity(), 1);
        fr.paths = vec![p0];
        fr.commit_updated_paths(&mut cloned);
        assert_eq!(cloned.updated_paths(), Some(&[p0][..]));
        assert!(cloned.updated_paths.as_ref().unwrap().capacity() >= 8);

        // Oversized (>64) update copies onto that entity without migrating huge capacity
        // back into FieldReader or onto unrelated entities on subsequent small updates.
        fr.paths = vec![p0; 200];
        fr.commit_updated_paths(&mut state);
        assert_eq!(state.updated_paths().unwrap().len(), 200);
        assert!(fr.paths.capacity() <= 128);

        fr.paths = vec![p1];
        fr.commit_updated_paths(&mut state);
        assert_eq!(state.updated_paths(), Some(&[p1][..]));
        assert!((8..=128).contains(&state.updated_paths.as_ref().unwrap().capacity()));
        assert!(fr.paths.capacity() <= 128);

        // Next small update on `state` swaps cleanly with the bounded buffer.
        let reclaimed_ptr = state.updated_paths.as_ref().unwrap().as_ptr();
        fr.paths = Vec::with_capacity(8);
        fr.paths.push(p2);
        fr.commit_updated_paths(&mut state);
        assert_eq!(state.updated_paths(), Some(&[p2][..]));
        assert_ne!(
            state.updated_paths.as_ref().unwrap().as_ptr(),
            reclaimed_ptr
        );
        assert!(fr.paths.capacity() <= 128);

        let mut other = FieldState::new();
        fr.paths = vec![p2];
        fr.commit_updated_paths(&mut other);
        assert_eq!(other.updated_paths(), Some(&[p2][..]));
        assert!(other.updated_paths.as_ref().unwrap().capacity() <= 128);

        // Oversized FieldReader scratch capacity after a large baseline followed by a small
        // delta does not transfer huge capacity onto a fresh entity.
        let mut fresh = FieldState::new();
        fr.paths = Vec::with_capacity(256);
        fr.paths.push(p1);
        fr.commit_updated_paths(&mut fresh);
        assert_eq!(fresh.updated_paths(), Some(&[p1][..]));
        assert!(fresh.updated_paths.as_ref().unwrap().capacity() <= 128);
        assert!(fr.paths.capacity() <= 128);
    }
}
