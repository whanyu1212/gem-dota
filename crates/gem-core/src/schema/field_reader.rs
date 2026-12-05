use std::fmt;

use crate::binary::{BinaryError, BitReader};

use super::field_path::read_field_paths_into;
use super::{
    Decoder, FieldPath, FieldPathError, FieldShape, FieldState, FieldStateError, FieldValue,
    SendTableSchema, SerializerId,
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
        read_field_paths_into(reader, &mut self.paths)?;
        let result = self.paths.iter().try_for_each(|&path| {
            let decoder = resolve_decoder(schema, serializer, path)?;
            let value = decoder.decode(reader)?;
            state.set(&path, value)?;
            Ok(())
        });
        self.paths = state
            .updated_paths
            .replace(std::mem::take(&mut self.paths))
            .unwrap_or_default();
        result
    }
}

#[derive(Clone, Copy)]
enum ReadValue {
    Value(Decoder),
    Length { element_depth: usize },
}

impl ReadValue {
    fn decode(self, reader: &mut BitReader<'_>) -> Result<FieldValue, FieldReadError> {
        match self {
            Self::Value(decoder) => Ok(decoder.decode(reader)?),
            Self::Length { element_depth } => {
                let length = reader.read_varuint32()?;
                let limit = LENGTH_LIMIT.get(element_depth).copied().unwrap_or(0);
                if length > limit {
                    return Err(FieldReadError::Length {
                        length,
                        depth: element_depth,
                        limit,
                    });
                }
                Ok(FieldValue::Unsigned(u64::from(length)))
            }
        }
    }
}

fn resolve_decoder(
    schema: &SendTableSchema,
    mut serializer_id: SerializerId,
    path: FieldPath,
) -> Result<ReadValue, FieldReadError> {
    let indices = path.indices();
    let mut position = 0;
    loop {
        let serializer = schema
            .serializers()
            .get(serializer_id.index())
            .ok_or(FieldReadError::Serializer(serializer_id))?;
        let field = indices
            .get(position)
            .and_then(|&index| usize::try_from(index).ok())
            .and_then(|index| serializer.fields.get(index))
            .map(|id| &schema.fields()[id.index()])
            .ok_or(FieldReadError::FieldIndex {
                serializer: serializer_id,
                path,
                position,
            })?;
        match (field.shape, indices.len() - position - 1) {
            (FieldShape::Simple(decoder) | FieldShape::FixedArray(decoder), _)
            | (FieldShape::VariableArray(decoder), 1) => return Ok(ReadValue::Value(decoder)),
            (FieldShape::FixedTable(_), 0) => return Ok(ReadValue::Value(Decoder::BOOLEAN)),
            (FieldShape::VariableTable(_), 1) => return Ok(ReadValue::Value(Decoder::UNSIGNED)),
            (FieldShape::VariableTable(_), 0) | (FieldShape::VariableArray(_), _) => {
                return Ok(ReadValue::Length {
                    element_depth: indices.len(),
                });
            }
            (FieldShape::FixedTable(next), _) => {
                serializer_id = next;
                position += 1;
            }
            (FieldShape::VariableTable(next), _) => {
                serializer_id = next;
                position += 2;
            }
        }
    }
}
